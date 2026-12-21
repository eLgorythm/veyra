# M146 Plan — CDP auth stage (`Fetch.authRequired` + `Fetch.continueWithAuth`)

## §0. Summary

El picked C (2026-11-28 19:10 WIB): CDP auth stage first, then the re-run of the
three testings. CORS Tier 3 is deferred, not cancelled.

**Scope: CDP server only (`crates/veyra-devtools`). Zero engine change, zero
BiDi change, zero new dependencies.** The engine already raises auth pauses
(M64 consult + M68 Digest retry); the BiDi server already answers them
(`network.authRequired` / `network.continueWithAuth`). The CDP server is the
only side that cannot: it auto-continues every `AuthPaused` immediately
(`server.rs` AuthPaused arm) and `Fetch.enable` accepts `handleAuthRequests`
and ignores it (M144 §5.4). M146 gives CDP the same stage BiDi has had since
M64, so Playwright's `setHTTPCredentials` and Puppeteer's `page.authenticate`
work over CDP — the reason the M64 auth gates are BiDi-only today.

**Deliverables:** `Fetch.authRequired` event + `Fetch.continueWithAuth`
command in the CDP server, one new CDP gate script
(`playwright-network-auth.mjs`, joins regressions as #174), eval doc
`docs/CDP_AUTH_STAGE_EVALUATION.md` (§§0–6 + §8 builder-written; §7
parent-written), wrap-up (ED §153, ARCH §3.149, ROADMAP, COMPATIBILITY "Since
M146", MEMORY.md, goal entry).

**Logs:** builder `~/workspace/m146-logs/`, parent `~/workspace/m146-logs-v/`.
Preserve the fixed binary at `~/workspace/m146-logs/fixed-bin/veyra-debug`
(parent copies it to `m146-logs-v/fixed-bin/`).

## §1. What ships

1. `Session` gains `fetch_handle_auth: bool` (`server.rs`, next to
   `fetch_enabled` / `fetch_patterns`; `Session::new` sets it `false`).
2. `Fetch.enable` reads `handleAuthRequests` as a bool (default `false`) and
   stores it on the session. Patterns handling is unchanged; arming is
   unchanged (the 0→1 `fetch_enabled` transition arms the target — an enable
   with `handleAuthRequests: true` arms the target exactly like any other
   enable, so the hook is installed and the Auth consult fires).
3. The `TargetEvent::AuthPaused` arm in `event_texts` stops auto-continuing:
   - If at least one session on the target has `fetch_handle_auth` set
     (sessions in `self.sessions` + `self.default_session`, mirroring the
     `FetchPaused` arm's routing), emit `Fetch.authRequired` to each of
     them and record `decision_tx` in each receiving session's
     `pending_interceptions` under the interception id (same table as the
     request pauses — the fail-open on detach / destroy / disable /
     disconnect then covers auth pauses with no new code).
   - If no session has the flag, auto-continue (`InterceptDecision::cont()`)
     — today's behavior, preserved exactly.
   - The arm keys on the flag ONLY. Auth delivery is NOT pattern-filtered:
     in Chrome `handleAuthRequests` is orthogonal to `patterns`.
4. `Fetch.continueWithAuth` as a new arm in `dispatch_fetch_action`
   (next to `continueRequest` / `fulfillRequest` / `failRequest`) AND in the
   normal dispatch match (next to the other Fetch actions) AND in the
   **inline path** in `await_with_live_events` (`server.rs:1982-1988`,
   currently four actions). The inline arm is REQUIRED, not optional: an
   auth pause happens while a navigation awaits, so the answer arrives
   while the dispatch loop is not running — without it the engine blocks
   forever (deadlock, not a slow test).
   - Params: `{requestId, authChallengeResponse: {response,
     username?, password?}}`.
   - `requestId` is looked up via the existing `take_pending` (unknown id →
     `INVALID_PARAMS, "No interception with id {request_id}"`, same as the
     other Fetch actions; missing `requestId` → `INVALID_PARAMS`).
   - `response: "ProvideCredentials"` → `InterceptDecision::ContinueWithAuth
     { credentials: Some((username, password)) }`; missing username or
     password → `INVALID_PARAMS`.
   - `response: "Default"` or `"CancelAuth"` → `ContinueWithAuth {
     credentials: None }` (resume with the 401 — both map to None, M64
     precedent: the engine treats them identically).
   - Any other `response` value → `INVALID_PARAMS`.
   - Returns `{}`.
5. `Fetch.disable` clears `fetch_handle_auth` alongside `fetch_enabled` /
   `fetch_patterns` (it already calls `resolve_pending_to_continue()` FIRST,
   which resolves auth pauses in the same table — no new code needed there).
6. New gate script `crates/veyra-devtools/tests/client/playwright-network-auth.mjs`
   (§4). It joins the regressions glob → **regressions 173 → 174**.
7. No engine tests (no engine change). If a pure helper is extracted (e.g.
   building the `authChallenge` object), unit-test it in `veyra-devtools
   --lib` (protocol module, M133 lesson); otherwise no new unit tests.

## §2. Protocol facts (read from source, not assumed)

### §2.1 Chrome shapes (DevTools Protocol, Fetch domain)

- `Fetch.authRequired` event params: `{requestId, request, frameId,
  resourceType, authChallenge}`. `authChallenge`: `{source:
  "Server"|"Proxy", origin, scheme, realm}`. **Live-protocol correction
  (builder, 2026-11-28, from tip-of-tree `browser_protocol.json` crawled
  12:16 UTC): the plan's first draft listed a `response` field on
  `authRequired` — the live text has NO `response` field; instead it has
  `frameId` and `resourceType`. §3.1 and §4 check 2 are corrected
  accordingly; `status_text` / `content_type_of` are not needed for the
  event.**
- `Fetch.continueWithAuth` params: `{requestId, authChallengeResponse:
  {response: "Default"|"CancelAuth"|"ProvideCredentials", username?,
  password?}}`. Returns `{}`.
- `Fetch.enable` params: `{patterns?, handleAuthRequests?}`. With
  `handleAuthRequests: true` and no patterns, Chrome pauses ONLY auth
  requests (no request-stage pauses). Veyra's `fetch_matches` differs
  (empty patterns = pause everything) — irrelevant here, because both real
  drivers always send patterns with `handleAuthRequests` (§2.2). Do NOT
  change `fetch_matches` in this milestone.

### §2.2 What the real drivers actually send (read 2026-11-28 from the pinned node_modules)

- **Playwright 1.65.0** (`playwright-core/lib/coreBundle.js:37846`):
  `info.session.send("Fetch.enable", { handleAuthRequests: true, patterns:
  [{ urlPattern: "*", requestStage: "Request" }] })` — sent whenever
  credentials are set OR user request interception is on (i.e. also when
  ONLY `setHTTPCredentials` is used). It also sends
  `Network.setCacheDisabled {cacheDisabled: enabled}` alongside (Veyra
  already handles it, M50).
- **Puppeteer 25.18.1 over CDP** (`puppeteer-core/lib/puppeteer/cdp/NetworkManager.js:307`):
  `client.send('Fetch.enable', { handleAuthRequests: true, patterns: [{
  urlPattern: '*' }] })`.
- **Playwright `_onAuthRequired`** (`coreBundle.js:37897-37911`): finds
  credentials by `event.request.url` (`findMatchingHttpCredentials`), dedupes
  on `authAttemptKey(event.requestId, isProxy)`, and sends
  `Fetch.continueWithAuth {requestId: event.requestId,
  authChallengeResponse: {response, username, password}}`. It does NOT look
  up a Request object by `requestId` — it echoes the id back.
- **Puppeteer `#onAuthRequired`** (`NetworkManager.js:367-385`): identical
  shape — dedupes on `event.requestId`, echoes it back in
  `Fetch.continueWithAuth`. It does NOT look up a Request by it.
- **Pairing**: both drivers pair request-stage pauses with Network events by
  `event.networkId`, NOT by `requestId` (Playwright `_onRequestPaused`:
  `const requestId = event.networkId`; Puppeteer `#onRequestPaused`:
  `const { networkId: networkRequestId, requestId: fetchRequestId } =
  event`). Veyra's `Fetch.requestPaused` already carries both
  (`requestId` = interception id, `networkId` = network request id) — that
  is why route interception works today.

### §2.3 Veyra facts (audited 2026-11-28)

- The actor mints a FRESH `intercept-N` id per consult
  (`actor.rs:3337`, `NEXT_INTERCEPT.fetch_add`). The request-stage pause
  and the auth-stage pause for one request have DIFFERENT interception ids,
  and neither equals the `network_request_id`. This is FINE for
  `Fetch.authRequired`: both drivers echo `event.requestId` back without
  cross-referencing it (§2.2), so **`Fetch.authRequired.requestId` = the
  auth consult's interception id** — the same convention as
  `Fetch.requestPaused.requestId`. Recorded as a deliberate, driver-verified
  choice, not a Chrome deviation to fix: in Chrome both ids are the Network
  request id, but Veyra's convention is proven by the gate (checks 2+3
  pass only if the echo works).
- `Fetch.authRequired` carries NO `networkId` (Chrome has none on this
  event; `Fetch.requestPaused` is the one that has it). Do not add it.
- `AuthPaused` fields (`actor.rs:218-234`, built at `actor.rs:3398`):
  `target_id, interception_id, url, method, resource_type,
  network_request_id, status (always 401), headers, challenges:
  Vec<(scheme, realm)>` (engine order = server header order), `from_cache,
  version, redirect_count, body_len, decision_tx`. The actor fails open
  BEFORE sending when `response` is missing or `challenges` is empty, so a
  pause the server cannot build never blocks the engine thread.
- Engine one-retry rule (M64 §2.2, non-negotiable): after a credential
  retry, a second 401 does NOT pause again — it loads as a normal 401
  document. The auth pause happens at most once per request.
- M68 Digest (engine-side, no work here): on `ContinueWithAuth {
  Some((u, p)) }` the engine re-issues the request itself, computing the
  Digest header (Digest first, Basic second) from the supplied credentials,
  with a bounded `stale=true` re-retry. The CDP server only supplies the
  credentials — Digest over CDP needs zero extra code. The gate proves it
  (check 7).
- `status_text(status)` and `content_type_of(headers)` live in
  `veyra-engine-api/src/network.rs:73,102` — shared, available if needed.
  (Not needed for the `authRequired` event itself: the live protocol text
  has no `response` field on it — see §2.1 correction.)
- `VeyraUrl::serialize_origin()` lives in `veyra-core/src/url.rs:86`
  (M142) — use it for `authChallenge.origin`.
- `Fetch.continueWithAuth` on the OLD tree (M145 binary) returns
  `METHOD_NOT_FOUND` (-32601, "Method not found", `server.rs:4736`).
- The `request` object mirrors `Fetch.requestPaused`: `{url, method,
  headers}` (header map). `frameId` from `ServerState::frame_id(target_id)`
  (same as the `FetchPaused` arm); `resourceType` from the `AuthPaused`
  event's `resource_type` field.

## §3. Design

### §3.1 `Fetch.authRequired` params

```json
{
  "requestId": "<auth consult interception id>",
  "request": { "url": "<url>", "method": "<method>", "headers": { "...": "..." } },
  "frameId": "<frame id for the target>",
  "resourceType": "<resource type, e.g. Document>",
  "authChallenge": { "source": "Server", "origin": "<serialized origin of url>",
                     "scheme": "<first challenge scheme>", "realm": "<first challenge realm>" }
}
```

- `authChallenge` is the FIRST challenge in engine order (the server's
  header order). BiDi carries ALL challenges (`authChallenges`); CDP
  carries one — Chrome's shape. The gate asserts the first (Basic on
  `/basic`, Digest on `/basic-digest`).
- `source` is always `"Server"`: no proxy support (407 out of scope, M64
  precedent). Playwright/Puppeteer read `source === "Proxy"` to pick proxy
  credentials — `"Server"` routes them to the HTTP credentials. Correct.
- No `response` field: the live protocol text has none on `authRequired`
  (corrected 2026-11-28, see §2.1). The 401-ness is by construction — the
  engine consults only on a 401 carrying `WWW-Authenticate`.

### §3.2 Decision mapping (see §1.4)

`ProvideCredentials` → retry with the supplied credentials (engine picks
Digest-first / Basic-second). `Default` / `CancelAuth` → resume with the
401. No phase check is needed in the CDP server: each consult mints its
own interception id (§2.3), so a decision reaches exactly the consult
that minted the id — a `ContinueWithAuth` addressed to a request-phase
pause's id is refused by the ENGINE with `NetError::Io` (M64, already
implemented; the CDP server passes decisions through without phase
knowledge). The BiDi dispatch layer's wrong-phase refusal (M61 rule)
has no CDP counterpart to write — record this in the eval, do not
re-implement it.

### §3.3 Routing and lifecycle

- Emit to every session on the target with `fetch_handle_auth` (sessions +
  default session), mirroring the `FetchPaused` arm. Insert `decision_tx`
  into each receiving session's `pending_interceptions` under the
  interception id. First decision wins (same as request pauses).
- No receiving session → auto-continue (today's behavior).
- `Fetch.disable` clears the flag; detach / destroy / disconnect resolve
  pending to Continue (same table). No new lifecycle code.
- No CDP-side auto-arm (unlike BiDi's M63): Playwright/Puppeteer re-enable
  Fetch per page/session themselves. The gate's check 8 proves it.

### §3.4 What is NOT in scope

- No engine change (auth consult, one-retry, Digest all exist).
- No BiDi change.
- No credential storage (each 401 pauses afresh within the one-retry rule,
  M64 precedent).
- No 407/proxy auth. No `Fetch.authRequired` for cached 401s beyond what
  the engine already consults (the consult covers cached responses too,
  M64 §2.1 — the CDP arm just delivers them).
- No change to `fetch_matches` (empty-patterns semantics untouched).
- No change to `Fetch.requestPaused.requestId` (interception id stays).

## §4. Gate — `playwright-network-auth.mjs` (new, CDP)

One script, Playwright-driven + one raw-CDP phase, in-script `http` fixture
mirroring the BiDi gate (`puppeteer-network-auth-bidi.mjs`): routes
`/basic` (Basic, `user:pass`, 401 + `WWW-Authenticate: Basic
realm="Veyra"`), `/basic-digest` (Digest-only, `realm="Veyra",
nonce="abc123"`, always 401 unless a valid Digest `Authorization` arrives —
verify with `node:crypto` md5 like the BiDi gate), `/basic-img` (1px PNG
behind Basic), `/basic-js` (sets `window.__authed`), `/app.js`, plus a
`hits` counter per route. Credentials `user` / `pass`
(`Basic dXNlcjpwYXNz`).

Phases in order (raw phase FIRST, then Playwright phases; the raw session
disables Fetch between phases so the two sessions never both hold pauses):

1. **Control** — no credentials anywhere → navigate `/basic` → 401 loads
   as a document (`UNAUTHORIZED-MARKER`), no hang.
2. **Raw CDP shape** — a raw WebSocket to the page target
   (`GET /json/list` → `webSocketDebuggerUrl`, `cdp-contexts.mjs`
   pattern) → `Fetch.enable
   {handleAuthRequests: true, patterns: [{urlPattern: "*", requestStage:
   "Request"}]}` (the exact params Playwright itself sends) → navigate
   `/basic` → wait for `Fetch.authRequired` (bounded 5 s) → assert:
   `requestId` present, `request.url` is the `/basic` URL,
   `frameId` is a non-empty string, `resourceType === "Document"`,
   `authChallenge.source === "Server"`,
   `authChallenge.origin === "http://127.0.0.1:<port>"`,
   `authChallenge.scheme === "Basic"`, `authChallenge.realm === "Veyra"`,
   and the event carries NO `response` field (live protocol text has
   none — see §2.1 correction)
   → answer `Fetch.continueWithAuth {requestId,
   authChallengeResponse: {response: "ProvideCredentials", username:
   "user", password: "pass"}}` → 200 + `SECRET-MARKER` → assert exactly
   ONE `authRequired` arrived for the navigation (no double-pause).
   The raw session is the only Fetch-enabled session in this phase, so
   it MUST answer every `Fetch.requestPaused` with `Fetch.continueRequest
   {requestId: event.requestId}` immediately (the same thing Puppeteer
   does when interception is on but no user routes exist) — an ignored
   request pause blocks the engine thread. Install that handler BEFORE
   enabling Fetch.
3. **Playwright `setHTTPCredentials`** — `context.setHTTPCredentials
   ({username: "user", password: "pass"})` → navigate `/basic` → 200 +
   `SECRET-MARKER`.
4. **Wrong credentials** — `setHTTPCredentials ({username: "wrong",
   password: "creds"})` → navigate `/basic` → 401 loads, no hang;
   exactly ONE `authRequired` (a raw WS connection to the page
   target — see the `Target.attachToBrowserTarget` note below —
   re-enabled as observer; it counts `authRequired` arrivals while
   Playwright answers them; both sessions receive the event,
   Playwright's answer wins the race, the raw session only
   observes).
   **Gate-design correction (builder, 2026-11-28, from the repro
   run):** the plan's first draft used `context.newCDPSession(page)`
   for the raw phases. That call fails on Veyra — Playwright
   implements it via `Target.attachToBrowserTarget`, which Veyra
   does NOT implement (known gap, listed in the follow-ups). The
   gate instead opens a raw WebSocket to the page target's
   `webSocketDebuggerUrl` from `GET /json/list` (the established
   `cdp-contexts.mjs` pattern; the `ws` package is loaded from the
   BiDi client's node_modules via `createRequire`). The page is
   first stamped to a `/blank` marker route so the target can be
   found by URL. This changes no milestone semantics — the raw
   phases still drive the same CDP methods on the same target.
5. **Clear credentials** — `setHTTPCredentials(null)` (Playwright sends
   `Fetch.disable`) → navigate `/basic` → 401 loads.
6. **Subresources** — `setHTTPCredentials({user, pass})` → navigate the
   page with `/basic-img` + `/basic-js` behind Basic → both load
   (`img.naturalWidth > 0`, `window.__authed === true`).
7. **Digest** — `setHTTPCredentials({user, pass})` → navigate
   `/basic-digest` → 200 (engine computes the Digest header).
8. **New page** — after authenticate, `context.newPage()` → navigate
   `/basic` → 200 (Playwright re-enables Fetch per page — no Veyra-side
   auto-arm needed).

**8 checks.** Exit 0 = all pass; exit 1 = failure with message on stderr.
Timeouts: navigations 10 s, raw `authRequired` wait 5 s — the script must
never hang the suite on the old tree (where no event ever arrives).

### §4.1 Negative control (expectations written BEFORE the run)

Run the new gate against the preserved M145 binary
(`~/workspace/m145-logs-v/fixed-bin/veyra-debug`, sha256 `2f36741a…`).
Expected: **2/8 pass, 6/8 fail** —

- PASS: check 1 (control — 401 loads with or without the auth stage),
  check 5 (clear — `Fetch.disable` + 401 loads).
- FAIL: check 2 (no `authRequired` ever arrives → 5 s wait expires),
  check 3 (Playwright answers nothing, 401 loads instead of 200),
  check 4 (wrong credentials — 401 loads, but the `exactly ONE
  authRequired` assertion fails: the observer counts 0),
  check 6 (subresources 401), check 7 (Digest 401), check 8 (new page 401).
- Failing set exactly **{2, 3, 4, 6, 7, 8}**. Any other set means the gate or
  the expectation is wrong — stop and adjudicate, do not adjust the
  expectation to fit the run (M112 precedent).

**Negctl correction (builder, 2026-11-28, BEFORE the negctl run):** the
plan's first draft expected 3/8 pass {1, 4, 5}. That was wrong: §4 check 4
asserts "exactly ONE `authRequired`", which cannot pass on the old tree
(the observer counts 0), so check 4 FAILS on the old tree. The 3/8
prediction contradicted §4's own assertion; the corrected expectation is
2/8 pass {1, 5}.

## §5. Risks and known deviations

- (a) `Fetch.authRequired.requestId` is the auth consult's interception
  id, not the Network request id (Chrome uses the Network id for both).
  Accepted: both drivers echo the id back without cross-referencing it
  (§2.2, source-read). The gate proves it end-to-end (checks 2+3).
- (b) `authChallenge` carries only the FIRST challenge (Chrome shape);
  BiDi carries all. If a server sends Basic+Digest, CDP shows the first
  (server order) while the engine would try Digest first on retry — the
  driver cannot see the second challenge. Chrome-faithful; no action.
- (c) A client that enables Fetch with `handleAuthRequests: true` and NO
  patterns gets request-stage pauses for every URL (Veyra's empty-patterns
  = pause everything, §2.1). Both real drivers always send patterns, so
  this only bites a hand-rolled client — and such a client must answer
  `Fetch.requestPaused` anyway. No change.
- (d) Two sessions with Fetch enabled on one target both receive the
  event and both hold a `decision_tx`; the first answer wins, the other
  entry lingers until session close. Same as request pauses today.
- (e) The raw phase must answer every `Fetch.requestPaused` with
  `continueRequest` or the engine blocks (§4 check 2). The gate script
  must install that handler BEFORE enabling Fetch.
- (f) Playwright's `_attemptedAuthentications` dedup is keyed on
  `event.requestId` — since the actor mints a fresh interception id per
  consult and the engine never pauses twice per request, the dedup never
  fires spuriously. No action.

## §6. Verification (parent)

- Builds debug + release exit 0 (same 3 pre-existing warnings).
- Gate `playwright-network-auth.mjs`: 8/8 on the fixed tree.
- Negctl vs M145 binary: 2/8 pass exactly {1, 5} (§4.1, corrected). Restore the
  fixed binary byte-identical (`cmp` + sha256 `2f36741a…`).
- Engine tests: no new engine tests (no engine change) — run
  `veyra-net --lib net_tests` 41/0 as a smoke check that nothing in the
  net crate moved.
- Battery, regressions (**173 → 174** with the new gate), raw 16/16,
  Gate 3 23/23, jscompat 78/0/0 both, probes 11/11 both + old 3/3
  effective. Expected battery delta **+0/+0/+0/+0** (no engine change;
  the new gate is client-side only).
- Cross-check the BiDi auth gate still passes inside regressions
  (`puppeteer-network-auth-bidi.mjs` — BiDi untouched, must stay green).

## §7. Wrap-up (after verification)

- Eval `docs/CDP_AUTH_STAGE_EVALUATION.md` §7 (parent-written, verdict).
- ENGINE_DECISIONS **§153**, ARCHITECTURE **§3.149**, ROADMAP entry,
  COMPATIBILITY "Since M146" (Fetch row — CDP method count **81 → 82**;
  note the re-baseline lands in the testing re-run that follows).
- MEMORY.md, goal entry via `user_goal.create_entry` (NOT the GOAL.md file).
- Report M146 DONE to El in Indonesian (measured numbers only), then
  immediately hand the re-run of the three testings to the Testing Veyra
  side chat (`602b4573-357a-471d-a1a8-d4bde5ff38a9`) per El's 2026-11-22
  instruction — no new choice opens until M146 + the re-run are done.

## §8. Builder notes

- Read the live DevTools Protocol text for `Fetch.authRequired` /
  `Fetch.continueWithAuth` FIRST (fetch the protocol JSON or the
  protocol docs page) and confirm §2.1 verbatim; correct the plan on the
  record if the live text differs (M139/M140/M142 precedent — a plan
  premise corrected from live spec text BEFORE code is a good outcome, not
  a failure).
- Repro-first: write the gate FIRST, run it against the current tree,
  confirm it fails the way §4.1 predicts (the gate must fail before the
  fix exists — if it passes on the unfixed tree, the gate is not testing
  the feature).
- Brevity guard: all long output to log files under
  `~/workspace/m146-logs/`; report back in ONE concise message (tallies +
  file paths only). Do not paste logs, diffs, or suite output into the
  report.
- Suites run SEQUENTIALLY; never start a second cargo run beside a live
  one. `cargo build --offline` (debug + release) before gates — gate
  scripts do not rebuild the binary.
- Copy the suite drivers from `~/workspace/m145-logs-v/` and update the
  hardcoded `L=` in EVERY one FIRST, then diff all of them against the
  previous milestone's (M80 lesson).
