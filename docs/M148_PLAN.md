# M148 Plan — `Target.attachToBrowserTarget`

## §0. Summary

El picked it 2026-11-29 12:38 WIB ("Lalu target.attach", after gassing
M147). Goal: Playwright's `browser.newBrowserCDPSession()` works against
Veyra, and `context.newCDPSession(page)` is proven working or fixed —
retiring the raw-WebSocket workarounds the M146/M147 gates use
(`GET /json/list` → `webSocketDebuggerUrl`).

**The inherited mechanism claim is WRONG — corrected here, before any
code.** The M146 gate comment (`playwright-network-auth.mjs:32`) and the
M147 plan §4 both say `context.newCDPSession(page)` "goes through
`Target.attachToBrowserTarget`". The parent verified against Playwright
1.65.0's own bundled source
(`crates/veyra-devtools/tests/client/node_modules/playwright-core/lib/coreBundle.js`):

- `context.newCDPSession(page)` → `rootSession.attachToTarget(targetId)`
  where `targetId` is the PAGE's target id (flat session on the root
  connection).
- `Target.attachToBrowserTarget` (no params, returns `sessionId`) is
  what `browser.newBrowserCDPSession()` uses, via `createBrowserSession()`.

So there are TWO consumers and the plan must repro BOTH against the
unfixed tree before scoping the fix. The genuinely missing method name
is `Target.attachToBrowserTarget` (today: `-32601 Method not found` —
builder to confirm by repro). Whether `newCDPSession(page)` works today
is UNKNOWN — it was never run against Veyra, only routed around.

## §1. Scope and seams

### §1.1 Repro-first (before any code)

Run a repro script against the UNFIXED tree (M147 binary
`ab213e14…`, debug) that attempts, in order, and records the exact
error or success of each:

1. `browser.newBrowserCDPSession()` → expect `-32601` (method
   missing). Then, through that session (if it somehow exists):
   `Browser.getVersion`.
2. `context.newCDPSession(page)` on a fresh page → record the
   ACTUAL outcome. Then, through it if it exists:
   `Runtime.evaluate("1+1")` and `Runtime.enable` + an event.
3. Raw `Target.attachToTarget` with the browser targetId from
   `GET /json/list` (kind `"browser"`) → expect success (the arm
   already handles it — this is the control proving the session
   machinery exists).

The repro sets the scope. If (2) works already, M148 is the
`attachToBrowserTarget` arm plus its detach edge (§1.3) and the gate.
If (2) fails, the builder diagnoses the REAL cause (candidates: the
root session on the browser websocket, the page `targetId` format,
`flatten` handling, session event routing) and fixes that cause —
no presupposed failure mode, no engine change to pass a test.

### §1.2 The arm

`Target.attachToBrowserTarget`, one arm in the shared Target dispatch
(`crates/veyra-devtools/src/server.rs`, next to `attachToTarget`,
~:2621). No params (an unexpected param is ignored, following the
`flatten` precedent — or `INVALID_PARAMS`; builder picks one and
records it). Returns `{ "sessionId": <id> }`. Implementation: reuse
the existing browser branch of `attachToTarget` — `self.new_session(None)`
(`server.rs:1284`) — which creates a browser-level session with no
target and no execution context and emits NO event. No new session
machinery, no new struct, no engine change, no BiDi change.

Session semantics (already in the code, the gate pins them):

- A browser session addresses NO target: `session_target` → `None`,
  `require_target` → `-32602` ("this method requires an attached
  target session") for `Page`/`Runtime`/other target methods.
- `Browser.*` and `Target.*` commands work through it
  (`Browser.getVersion`, `Target.getTargets`, `Target.createTarget`).
- Commands carrying its `sessionId` on the same connection resolve
  via `resolve_session` → `SessionKey::Named`; events for it are
  tagged with the `sessionId` (flat mode, `server.rs:1783`).

### §1.3 Detach edge (real, found in audit)

`Target.detachFromTarget` unconditionally pushes a
`Runtime.executionContextDestroyed` event with the detached session's
`context_id` (`server.rs:2657–2675`). A browser session never had a
context created (the attach branch emits no
`executionContextCreated`), so detaching one would emit a BOGUS
destroyed event for a context that never existed. Fix in this
milestone: skip the event when the detached session's `target_id`
is `None` (the return of `detach_session` already carries
`Option<u64>` — the arm just ignores it today). The gate pins:
detach a browser session → `{}` with NO following
`executionContextDestroyed`; detach a page session → the event
still arrives (existing behaviour, unchanged).

### §1.4 `Target.getTargets` browser entry (audit note)

`getTargets` already lists the browser target first (kind
`"browser"`, `server.rs:2520–2545`) — but its `attached` flag is
hardcoded `false` even while a browser session exists (page entries
compute `attached` from live sessions). In scope for this milestone
if it is a one-line change in the same arm region: set the browser
entry's `attached` from whether any session has `target_id == None`.
If it touches more than that, leave it and record it as a follow-up —
do not expand the milestone for a cosmetic flag.

### §1.5 Event delivery to a browser session (scope decision)

In Chrome, a browser session receives `Target` domain events
(`targetCreated`, `targetDestroyed`, `targetInfoChanged`,
`attachedToTarget`/`detachedFromTarget` for other sessions).
Veyra's broadcast already fans events out per connection; whether a
browser-level session receives the Target events is decided by the
existing `event_texts` routing — the builder checks it in code and
the gate asserts the OBSERVED behaviour: at minimum, creating a new
page while a browser session is attached must deliver
`Target.targetCreated` on that session with its `sessionId`
(and `attachedToTarget` for the page attach, if the routing emits
it). If the routing does not deliver Target events to browser
sessions at all, that is a REAL gap to fix in this milestone (same
file, same routing function) — not a gate adjustment. Record what
the routing does before changing it.

### §1.6 OUT of scope

- BiDi: untouched. No engine change expected (server-only, like
  M146). No `Target.setAutoAttach` behaviour change. No auto-attach
  of the browser target on connect. No changes to the M146 auth gate
  or any existing gate script (the new gate is standalone; retiring
  the raw-WS phase inside `playwright-network-auth.mjs` is a
  follow-up, recorded, not done here — the M146 gate stays green
  as-is). No Puppeteer pin change.

## §2. Protocol facts (live text, read BEFORE code)

- `Target.attachToBrowserTarget`: no parameters; returns
  `{ "sessionId": string }`. "Attaches to the browser target."
  Verify from tip-of-tree `browser_protocol.json` (the M146 crawl
  from 2026-11-28 is in the repo history; re-crawl if it is stale)
  and record the exact shape in the eval.
- `Target.attachToTarget`: `{ targetId, flatten? }` → `{ sessionId }`.
- `Target.detachFromTarget`: `{ sessionId }` → `{}`.
- `Target.getTargets` returns `targetInfos`, the first of which is
  the browser target in Veyra (kind `"browser"`).
- Playwright 1.65.0 (bundled `coreBundle.js`, verified by the parent):
  `newBrowserCDPSession` → `Target.attachToBrowserTarget`;
  `newCDPSession(page)` → `attachToTarget(page targetId)`.

## §3. Gate — repro-first, then a new script

New gate script
`crates/veyra-devtools/tests/client/playwright-target-attach-browser.mjs`
(exit 0 = all checks pass; JSON summary on stdout, per-check lines
on stderr; server spawned here, debug `veyra devtools --port 0`).
Checks (numbered; the negctl expectation in §4 is written against
these numbers):

1. `browser.newBrowserCDPSession()` returns a `sessionId`
   (string, non-empty).
2. `Browser.getVersion` through that session returns
   `protocolVersion` (string).
3. `Target.getTargets` through that session lists the browser
   target first (kind `"browser"`) AND the page target.
4. `context.newCDPSession(page)` returns a session; `Runtime.evaluate`
   through it returns `2` for `1+1`.
5. `Runtime.enable` through the page session, then an evaluate that
   throws → `Runtime.exceptionThrown` arrives on that session
   (with its `sessionId` in the message).
6. A NEW page created while the browser session is attached →
   `Target.targetCreated` arrives on the browser session with its
   `sessionId`.
7. `Target.detachFromTarget` on the browser session → `{}` and NO
   following `Runtime.executionContextDestroyed` on that connection.
8. After detach, a command with the dead `sessionId` → error
   naming the unknown session (`-32602` or the existing "Unknown
   session id" text — record the actual code).
9. `Target.detachFromTarget` on the page session → `{}` AND the
   `Runtime.executionContextDestroyed` event still arrives (the
   pre-existing behaviour, unchanged).

The repro script (§1.1) is a separate scratch file, deleted after
the eval records its output (or kept as a diag script in the client
dir if it earns its keep — parent decides in §7).

## §4. Negative control

Run the §3 gate on the UNFIXED tree (M147 binary `ab213e14…`)
BEFORE the fix. Expectations, written before the run:

- Checks 1–3, 6, 7, 8 FAIL (method missing, `-32601`).
- Check 4: UNKNOWN — record the actual outcome; it is the
  repro result, not a prediction. If it passes on the old tree,
  the milestone does not "fix" it and the gate keeps passing on
  both trees for check 4 (recorded, not hidden).
- Check 5: fails iff check 4 fails.
- Check 9: PASSES on the old tree (pre-existing behaviour).

The builder writes the §4 table into the eval from the actual run,
including the verbatim error for check 4. The parent re-runs the
negctl independently.

## §5. Risks / watchlist

- The `attached` flag change (§1.4) must not change page-entry
  behaviour; it is one expression on the browser entry only.
- A browser session with `Fetch.enable` + `handleAuthRequests`:
  `fetch_handle_auth` lives on the Session; a browser session has
  no target, so `Fetch.enable` on it must fail cleanly via
  `require_target` (or be accepted inertly — record the actual
  behaviour; do NOT invent interception for the browser target).
  The M146 auth refcount is keyed by target id; a browser session
  must never insert a `None` key into it.
- Do not "fix" the gate by routing `newCDPSession` through the
  raw page websocket (the M146 workaround) — the point of M148 is
  that the Playwright calls work directly.
- If the §1.5 event-routing gap turns out to need the broadcast
  loop changed, keep the change to the routing function and
  re-run the M141 silence gate + the combined gate (they are the
  regression tripwires for that loop).

## §6. Verification (builder) + hashes

- Builds debug + release, exit 0; warnings counted (3 pre-existing
  in `veyra-js`).
- New gate: all 9 checks on the fixed tree; negctl per §4 on the
  M147 binary.
- Engine smoke: `cargo test -p veyra-net --lib net_tests` 41/0
  (no engine change expected).
- Battery (`run-battery.sh`, `--no-fail-fast`), then RESTORE the
  preserved binary before the suites (cargo test rebuilds the bin
  target differently — M146/M147 lesson).
- Regressions: 178 → **179** (the new gate script joins via the
  `playwright-*.mjs` glob); raw 16/16; Gate 3 23/23; jscompat
  78/0/0 both; probes 11/11 both + old 3/3.
- Cross-check delta vs M147: +0/+0/+0/+0 (the new gate is a
  regression script, not a battery test).
- M147 fixed binary sha256:
  `ab213e1472ef082ca888e71b58dd95757c76578a54972d2a63af9171ffc9432f`
  (debug), release `b93a1da3c4d211db691305d1484dfa25b01b0f56cd12019644fec5ebade1cc34`.
  Preserved at `~/workspace/m147-logs/fixed-bin/veyra-debug`.
  Parent logs: `~/workspace/m148-logs-v/`; builder logs:
  `~/workspace/m148-logs/`.
- CDP methods 83 → **84**.
