# M63 Evaluation — Interception follows new tabs (`browserContext.route()` fan-out / auto-arm)

Status: **IN PROGRESS** (builder report; §7 is the parent's)

## §1 — Scope

An intercept added with NO `contexts` covers tabs created
AFTER the add. The M60 Tier 1 snapshot limitation is closed:
interception becomes scope-based, not snapshot-based.

**Step 0 probe** (`~/workspace/m63-logs/step0-probe.log`,
run against the pre-M63 debug binary): the gap, verbatim.

- Session 1: `session.new` → `browsingContext.create` (A,
  context 2) → `network.addIntercept {phases:
  ["beforeRequestSent"]}` (NO `contexts`) →
  `{intercept: "intercept-1"}` → `browsingContext.create`
  (B, context 3) → navigate B → **0 blocked
  `beforeRequestSent` events for B**; the navigate completed
  with no decision; fixture hits `/page 0→1`, `/style.css
  0→2` (the probe fixture has no freshness lifetime, so the
  preload + main fetch both hit — see §5(f); the proof is
  the zero blocked events, not the hit count).
  `RESULT: B NOT intercepted (gap proven pre-M63)`.
- Session 2 (separate connection): create A2 (context 4) →
  `addIntercept {phases, contexts: [A2]}` →
  `{intercept: "intercept-2"}` → create C (context 5) →
  navigate C → **0 blocked events for C**; hits `/page
  1→2`, `/style.css 2→4`. `RESULT: C NOT intercepted
  (control holds)`.

**Spec (W3C WebDriver BiDi WD 2026-06-22 §7.5.5.2, read
by the parent in the plan).**
`network.AddInterceptParameters` = `{phases:
[+InterceptPhase], ?contexts: [+browsingContext.
BrowsingContext], ?urlPatterns: [*UrlPattern]}` — there is
NO `userContexts` parameter. The remote-end steps store the
intercept with `browsingContexts` = the navigables list, or
null when `contexts` is absent. The spec's model is
therefore NON-snapshot: an intercept with no `contexts`
applies to every navigable, present and future. Veyra's M60
Tier 1 snapshot (live targets resolved once at add time,
`Intercept.targets: Vec<u64>`) was the deviation this
milestone fixes. The `contexts` field is already kept
as-sent on the `Intercept` (`session.rs:28-40`:
`contexts: Option<Vec<String>>` with `None` = all) — the
auto-arm logic reads exactly that field.

**`browserContext.route()` — restated honestly (same
pattern as M60's `page.route()` correction and M62's
`setCacheDisabled` correction).** Playwright's
`browserContext.route(pattern, handler)` is a context-level
route: one handler for every page in the context, including
pages opened later. Playwright 1.65.0 CANNOT attach to an
arbitrary BiDi endpoint (recorded gap), so the Playwright
API itself is NOT tested in this milestone. What is built
and proven is the engine-side capability its implementation
needs: an intercept that follows new tabs. **No
user-context scoping is invented:** the spec's
`addIntercept` has no `userContexts` param, and accepting
user-context ids in `contexts` would be a spec deviation
(a non-top-level-traversable id is `invalid argument` —
pinned by Gate 2 phase F: a non-numeric context id errors
`invalid argument`). A client that wants context-scoped
interception adds ONE global intercept and filters events
by context client-side — which works once auto-arm exists.
User-context-scoped intercepts stay a named follow-up.

## §2 — Design (as built)

### §2.1 The mechanism (one hook point)

On `TargetEvent::Created`, in the per-session forwarder
(`target_event_to_bidi_events`, `dispatch.rs:2501`), for
each of the session's intercepts whose `contexts` is
`None`: if the new target id is not already in
`intercept.targets`, push it, then call `rearm_session`
(`dispatch.rs:397`) — which recomputes `armed_targets` as
the union of all intercepts' `targets`, diffs it, and syncs
the actor's shared refcount (≤1 unit per target per
session). That is the WHOLE change in behaviour; everything
downstream reuses existing machinery:

- The RWS hold (`session_arms_target`, `dispatch.rs:360`)
  reads `armed_targets` — a newly armed tab's first
  navigation is held exactly like a tab armed at add time.
  No hold/pump change.
- `removeIntercept` / session end / disconnect: unchanged.
  `rearm_session` recomputes the union, so removing the
  intercept disarms its auto-armed targets;
  `resolve_session_intercepts` still fails open.
- Multi-session: each session's forwarder arms only ITS OWN
  intercepts (the `session` param). A session with no global
  intercept arms nothing. The actor refcount is per-target,
  so two sessions arming the same target is safe (M60
  design).

**Why the forwarder, not the `browsingContext.create`
handler:** the forwarder sees EVERY target creation
(including tabs created via CDP `Target.createTarget` or
another BiDi session's create), while the create handler
only sees this session's creates. The precedent for
mutating session state inside the converter already exists:
the `FetchPaused` arm (`dispatch.rs:2528`) stores the
pending decision there. If the session is `None` in the
converter, arming is skipped (there is no session to arm
for). A non-numeric target id cannot parse to `u64` and is
skipped the same way (defensive; all real target ids are
numeric).

### §2.2 What must NOT change (and did not)

- Intercepts with explicit `contexts`: a new tab is never
  in the list, so it is never armed — spec-faithful, pinned
  by Gate 0 (`created_does_not_arm_explicit_contexts_intercept`),
  Gate 1 step 3, and Gate 2 phase E (the permanent
  regression for the plan's §2.2).
- The `Intercept.contexts` as-sent field: kept (the
  auto-arm decision reads it; it was not replaced with a
  boolean).
- The hold/pump/suppression machinery (M60/M61): untouched.
  The `isBlocked` event shape, the duplicate-event
  invariant, and the fail-open rules are all unchanged.
- CDP `Fetch` behaviour: Gate 3 runs
  `playwright-intercept` + `cdp-intercept` unmodified (CDP
  has no auto-arm concept — Fetch is enabled per target by
  the driver).

## §3 — Files changed

- `crates/veyra-bidi/src/dispatch.rs` — the
  `TargetEvent::Created` arm gains the auto-arm block
  (~25 lines) + 4 Gate 0 tests in the same file's test
  module (+ 3 small helpers).
- `crates/veyra-bidi/src/session.rs` — the `Intercept`
  doc comment updated: the M60 "a tab created later is NOT
  auto-armed" line was stale after M63 (it now describes
  the M63 rule: global intercepts gain later tabs,
  explicit-`contexts` intercepts never do).
- New gate scripts (§4): `crates/veyra-bidi/tests/client/
  puppeteer-network-route-bidi.mjs` (Gate 1),
  `raw-network-route-bidi.mjs` (Gate 2).
- No engine, CDP, loader, or protocol change. No new error
  code.

## §4 — Gates

All gates run SEQUENTIALLY. `cargo build --offline`
(debug + release, exit 0 both) before any gate — the binary
is the gate precondition (M59 lesson). Builds were already
current at milestone start (both completed in ~3 s) and
re-run after the implementation (debug + release exit 0).

### Gate 0 — Rust tests

BiDi lib: **48/48** (M62: 44; +4 new M63 tests, all green;
log `~/workspace/m63-logs/gate0-bidi-lib.log`).

- `created_auto_arms_global_intercept` — a global intercept
  (no `contexts`, covering live tab 1) gains tab 2 on a
  simulated `TargetEvent::Created` through the forwarder
  path: tab 2 lands in the intercept's `targets` AND in
  `armed_targets`, and the actor refcount moves
  (`is_interception_enabled(2)` false → true). A second
  `Created` for the same tab is a no-op (no duplicate
  target, no double refcount unit).
- `created_does_not_arm_explicit_contexts_intercept` —
  intercept with `contexts: ["1"]` + `Created` for tab 2 →
  targets stay `[1]`, tab 2 not in `armed_targets`, actor
  refcount unmoved.
- `remove_intercept_disarms_auto_armed_tab` — global add,
  `Created` for tab 2 (armed), `network.removeIntercept` →
  tab 2 leaves `armed_targets`, refcount drops for tabs 1
  and 2.
- `created_with_no_intercepts_is_noop` — no intercepts →
  `Created` does nothing; no session at all → nothing to
  arm for, no panic.

### Gate 1 — Puppeteer over BiDi (`puppeteer-network-route-bidi.mjs`, NEW)

**41 assertions, ALL STEPS OK**
(log `~/workspace/m63-logs/gate1.log`).

Fixture server with hit counts (`/page` doc, `/style.css`,
`/app.js`, `/img.png`; subresources `Cache-Control:
max-age=60`, the M62 shape — see §5(e)). Decisions are
driven via `browser.connection.send` (deviation (c)).

1. Control load on page A (no interception): 4 requests,
   all `canBeIntercepted() === false`, hits `{1,1,1,1}`,
   red CSS applied, script ran.
2. Raw `addIntercept {phases: ["beforeRequestSent"]}` with
   NO `contexts` → `browser.newPage()` (tab B, created
   AFTER the add) → navigate B: all 4 requests
   `canBeIntercepted() === true`, all 4 answered via
   `conn.send` (CSS fulfilled with the alt stylesheet, the
   rest continued), zero handler errors, hits `{2,1,1,1}`
   (CSS never fetched; js/img served from the shared
   default-context cache), alt blue CSS applied, script ran.
3. Control (deviation (a)): global intercept removed, then
   a second intercept with `contexts: [A]` only → new page
   C → navigate C: 4 requests, all
   `canBeIntercepted() === false`, hits `{3,1,1,1}` (doc
   only; subresources from cache), red CSS applied, script
   ran.
4. Disarm (deviation (b)): global intercept re-added, then
   `removeIntercept` → re-navigate B (auto-armed in step
   2): 4 requests, all `canBeIntercepted() === false`, hits
   `{4,1,1,1}`, real red CSS applied; new page D → navigate
   D: 4 requests, all unblocked, hits `{5,1,1,1}`, red CSS,
   script ran.
5. Fresh global intercept → a tab created in a NEW user
   context (`browser.createBrowserContext()`) → its requests
   ARE blocked (all 4 `canBeIntercepted() === true`, all 4
   answered, zero handler errors), hits `{6,1,2,2}` (the new
   user context has its own cold cache partition, so js/img
   are fetched for real after the continue; the CSS is
   fulfilled), alt blue CSS applied, script ran.

### Gate 2 — raw BiDi (`raw-network-route-bidi.mjs`, NEW)

**103 assertions, ALL STEPS OK**
(log `~/workspace/m63-logs/gate2.log`).

Raw WebSocket BiDi, two connections. Blocked events are
answered by a `decideRequest` callback invoked from
`onmessage` (the M61 raw-gate shape — the navigate reply
waits for the decision, so answering after the await would
deadlock). Fixture as Gate 1, hit-counted.

- Phase A: create A → `addIntercept` no-`contexts` →
  create B → navigate B: exactly 4 blocked
  `beforeRequestSent` (rc=0, `isBlocked: true`,
  `intercepts: ["intercept-1"]`, context B, method GET,
  integer timestamp), exactly 4 `beforeRequestSent` total
  (no duplicates), 4 `responseCompleted`, all 4 answered
  with `continueRequest`, zero decide errors, hits
  `{1,1,1,1}` (cold default-context cache, preload skipped
  while the hook is installed).
- Phase B: `browser.createUserContext` → create C in it →
  navigate C: 4 blocked (same field-for-field shape),
  4 answered, zero decide errors, hits `{2,2,2,2}` (the new
  user context has its own cold cache partition).
- Phase C: a SECOND session (no intercepts) creates D →
  navigate D: 4 `beforeRequestSent`, **zero blocked**, 4
  `responseCompleted`, hits `{3,2,2,2}` (doc re-fetched,
  subresources from the shared default-context cache) —
  arming is per-session.
- Phase D: `removeIntercept` → `{}` → create E → navigate
  E: 4 `beforeRequestSent`, zero blocked, 4
  `responseCompleted`, hits `{4,2,2,2}`.
- Phase E: explicit-`contexts: [A]` intercept → create F →
  navigate F: 4 `beforeRequestSent`, zero blocked, 4
  `responseCompleted`, hits `{5,2,2,2}` — the permanent
  regression for §2.2.
- Phase F: error cases — unknown-context add →
  `no such browsing context`; non-numeric context id
  (`"ctx-1"`, a user-context id) → `invalid argument`;
  `removeIntercept` of an unknown id → `no such intercept`.

### Gate 3 — CDP + M59/M60/M61/M62 BiDi, unmodified

All green (logs `~/workspace/m63-logs/gate3-*.log`).

- CDP: `playwright-network`, `cdp-network`,
  `playwright-intercept`, `cdp-intercept` — all
  `{"ok":true}`.
- M59: `puppeteer-network-bidi` (30 OK lines),
  `raw-network-bidi` (201 OK lines).
- M60: `puppeteer-network-intercept-bidi` (28),
  `raw-network-intercept-bidi` (56).
- M61: `puppeteer-network-response-bidi` (49),
  `raw-network-response-bidi` (190).
- M62: `puppeteer-network-cache-bidi` (42),
  `raw-network-cache-bidi` (46).

## §5 — Deviations (all require the parent's read)

(a) **Gate 1 step 3 removes the global intercept before
adding the scoped one.** As the plan's §5 step list is
written, C would be blocked by the still-live global
intercept (that is the whole point of M63) and the control
would prove nothing about explicit `contexts`. The control
must isolate the scoped intercept — the same isolation the
plan's §0 probe control #4 uses (a separate session with
only the scoped intercept). The assertion itself is
unchanged: a new tab under a `contexts: [A]`-only intercept
is not blocked.

(b) **Gate 1 step 4 re-adds the global intercept before
removing it, and additionally re-navigates B.** Step 3
removed the first global intercept, so step 4's
`removeIntercept (global)` needs a fresh one. The
re-navigation of B — the tab auto-armed in step 2 — is the
direct proof that disarm reaches auto-armed targets: after
removal, B's requests are `canBeIntercepted() === false`
and its CSS is the real red sheet again. The plan's D-only
navigation cannot show this, since D was never armed; D is
still navigated too (not blocked).

(c) **Gate 1 decisions go through `conn.send`, NOT
`request.continue()` / `request.respond()`.** Puppeteer's
high-level API throws `Request Interception is not
enabled!` for a raw-added intercept: its
`verifyInterception` checks the page's own flag, set only
by `page.setRequestInterception(true)` — and that method
adds its OWN intercept (it cannot adopt an existing one).
Proven by the debug probe
(`~/workspace/m63-logs/debug-hang.mjs`, kept in the log
dir): after a global raw add, B's document request arrived
with `canBeIntercepted=true`, and `req.continue()` threw
exactly that error; the navigate then hung until the 15 s
watchdog fired (the first Gate 1 run hung the same way for
>4 minutes before being killed). The decisions therefore
use `conn.send('network.continueRequest', {request:
req.id})` / `conn.send('network.provideResponse', ...)`
with `req.id` as the network request id — the M61 Gate 1
shape. The Puppeteer-visible proof of the pause is
`canBeIntercepted() === true` on the Request plus the
successful load after the raw decisions. (`core/Request.js`
has internal `continueRequest` / `provideResponse` via
`#session.send`; only the public `HTTPRequest` methods
gate on the page flag.)

(d) **Gate 2 test bug (implementation correct both
times).** The first Gate 2 run reported 2 failures:
`eq(s1.decideErrors, [], 'A-B-no-decide-errors')` — the
script's `eq` uses `===`, so `[] === []` is false by
reference. Both "failures" printed `expected [], got []`.
Fixed by comparing `JSON.stringify(...)` to `'[]'`;
re-run: 103 assertions, ALL STEPS OK.

(e) **Gate 1 fixture: subresources carry
`Cache-Control: max-age=60` (the M62 shape), and the hit
expectations follow the shared-context-cache model.** The
first Gate 1 run (no freshness lifetime) failed step 1:
`/style.css` and `/app.js` hit twice on the first load
(preload fetch + main fetch, the response not being
cacheable). With `max-age=60` the expectations are:
step 1 `{1,1,1,1}` (preload warms, main reads cache);
step 2 `{2,1,1,1}` (B's js/img served from the shared
default-context cache warmed by step 1 — M42 partition;
preload is skipped while the hook is installed, M60
deviation (k)); steps 3–4 doc-only rises; step 5
`{6,1,2,2}` (the new user context's partition is cold).
Two facts behind the model were verified in code, not
assumed: the HTTP cache is `HashMap<context, MemoryCache>`
(`client.rs:600`, one `MemoryCache` per user context), and
cache-hit subresources DO reach the hook — the loader's
phase 2 consults the hook before the batch fetch
(`loader.rs:545`), so a cached js/img on an armed tab
pauses, is continued, and is served from cache with no new
server hit.

(f) **Step 0 probe fixture had no freshness lifetime, so
`/style.css` hit twice on B (preload + main fetch).**
The probe's evidence is the zero blocked events, not the
hit count — unaffected.

## §6 — Regression, battery, M11, fuzz, true-no-default

**Regression: 70/70.** The runner covers 65 scripts
(23 `playwright-*.mjs` + 30 `cdp-*.mjs` + 12
`puppeteer-*.mjs`, including the new
`puppeteer-network-route-bidi.mjs`): **pass=65 fail=0**
(log `~/workspace/m63-logs/regressions.log`) — including
`playwright-wikipedia.mjs` this run (no environmental
flake to prove away). The 5 raw scripts run separately,
all `ALL STEPS OK`: `raw-network-bidi`,
`raw-network-intercept-bidi`, `raw-network-response-bidi`,
`raw-network-cache-bidi`, `raw-network-route-bidi` (logs
`~/workspace/m63-logs/reg-raw-*.log`).

**Battery** (driver `~/workspace/m63-logs/run-battery.sh`,
copied from the M62 parent driver with `L=` updated FIRST;
logs `~/workspace/m63-logs/battery-*.log`, progress in
`battery-progress.txt`; total wall time ~9 min,
17:18:02–17:27:00 WIB):

| suite | M63 | M62 | delta |
|---|---|---|---|
| default | 1100/0 | 1096/0 | +4 |
| real-text | 1120/0 | 1116/0 | +4 |
| no-default | 1100/0 | 1096/0 | +4 |
| stub (`veyra-js`, no-default) | 45/0 | 45/0 | 0 |
| paint | 38/0 | 38/0 | 0 |
| bidi (lib + integration) | 69/0 | 65/0 | +4 |
| devtools | 106/0 | 106/0 | 0 |

The +4 everywhere is exactly the four new Gate 0 tests —
no other movement. No flakes in this run (the default run
read 1100/0 on the first pass; the known `m12` probe-counter
flake did not appear).

**M11 hashes: unchanged.** `m11_style_hashes_unchanged`
(`veyra-style`) and `m11_geometry_hashes_unchanged`
(`veyra-layout`) both pass (1 passed each). The pinned
constants in source match the plan verbatim: style
`0x6a9085a8656cf962` / flex-grid `0xcb0928bc735737b3`
(`computed.rs:924,931`); geometry `0x4ce347036db9a169` /
`0x4b8561e050956a0d` / `0x8c6fc9f7a14434c7` /
`0xbe223f555cf2551a` / `0xd91d7e71817466e3` /
`0x096f805fbe8b3dbc` (`layout.rs:2172-2177`).

**Fuzz: 2000/2000, 0 panics** (seed 42, log
`~/workspace/m63-logs/fuzz.log`; slowest iteration
10,756 µs, #0).

**True-no-default: 70 passed / 47 failed** (exit 101,
expected — the 47 pre-existing js-dependent tests with no
`cfg` gate). The failure set, normalized by test name
(strip the trailing `... FAILED`), is **byte-identical to
M62's: 47/47** (normalized list saved as
`~/workspace/m63-logs/true-nodefault-failed.txt`).

## §7 — Parent verification (2026-11-11 ~00:40 WIB)

Parent re-ran everything independently. Every number matches the builder's exactly.

**Implementation read.** The `TargetEvent::Created` arm (dispatch.rs:2501–2535) matches plan §2.1 exactly: it fires only when the session is `Some(id)` and the target id parses as `u64`; it iterates `s.intercepts.values_mut()` and pushes the target only into intercepts with `contexts.is_none()` that do not already contain it; it calls `rearm_session(state, id)` only when `changed == Some(true)`. Explicit-`contexts` intercepts never auto-arm. The `session.rs` doc comment update (the stale M60 "NOT auto-armed" line) is in place. No engine/CDP/loader/protocol change — confirmed by the diff shape (dispatch.rs + session.rs + tests + two gate scripts only).

**Deviations — all accepted.**

- (a) Gate 1 step 3 removes the global intercept before adding the scoped `[A]` one. Legitimate test isolation: otherwise C would be blocked by the still-live global and the control would prove nothing. Assertion intent unchanged.
- (b) Gate 1 step 4 re-adds the global intercept (step 3 removed it) and additionally re-navigates B. Legitimate: it is the direct proof that disarm reaches auto-armed targets. D is still navigated too.
- (c) Gate 1 decisions go via `conn.send`, NOT `request.continue()`/`respond()`. Parent verified the driver fact independently in Puppeteer source: `api/HTTPRequest.js:231` asserts `this.interception.enabled` ("Request Interception is not enabled!"), and `verifyInterception()` is called at :263 (continue), :329 (respond), :374 (abort). The flag is set only by `page.setRequestInterception(true)`, which adds its OWN intercept and cannot adopt an existing one — so a raw-added intercept is unanswerable through the Puppeteer API by construction. The `conn.send` shape is forced by the driver, same as M61's Gate 1. The first Gate 1 run's >4 min hang (killed by the builder; the two SIGTERM entries in the handoff) was exactly this — the builder killed its own hung process, not a test failure. The Puppeteer-visible proof is `canBeIntercepted() === true` plus a successful load after raw decisions.
- (d) Gate 2 test bug (`[] === []` via `===`): stringify comparison fix; implementation correct.
- (e) Gate 1 fixture needs `Cache-Control: max-age=60` on subresources (M62 shape). Parent verified the two code facts behind the hit-count model: the HTTP cache is `Mutex<HashMap<String, MemoryCache>>` (client.rs:600 — one `MemoryCache` per user context, the M42 partition), and cache-hit subresources DO reach the hook (loader phase 2 consults the hook before the batch fetch, loader.rs:545 — consistent with M50's established behaviour).
- (f) Step 0 probe fixture had no freshness lifetime (`/style.css` hit twice: preload + main fetch); evidence (zero blocked events) unaffected.

**Gates (parent run, logs `~/workspace/m63-logs-v/`).** Gate 0 BiDi lib **48/48**, all four new test names present and ok (`created_auto_arms_global_intercept`, `created_does_not_arm_explicit_contexts_intercept`, `remove_intercept_disarms_auto_armed_tab`, `created_with_no_intercepts_is_noop`). Gate 1 `puppeteer-network-route-bidi.mjs` **ALL STEPS OK** — 42 ` OK$` lines = 41 assertions + the "ALL STEPS OK" summary line (counting nuance: the step-prefix grep catches only 39 because two assertions carry a different prefix; the total matches the builder's 41 exactly). Gate 2 `raw-network-route-bidi.mjs` **ALL STEPS OK** — 104 ` OK$` lines = 103 assertions + summary. Gate 3: CDP 4/4 `{"ok":true}` + M59/M60/M61/M62 BiDi 8/8 ALL STEPS OK, unmodified.

**Regression: 65/65 runner + 5/5 raw = 70/70.** The parent's run passed `playwright-wikipedia.mjs` at 9,306 ms (under the 10 s timeout; the builder's run passed it too). No environmental proof procedure needed this time.

**Battery (parent driver, 439 s, clean end-to-end, logs `~/workspace/m63-logs-v/`):** default **1100/0**, real-text **1120/0**, no-default **1100/0**, stub **45/0**, paint **38/0**, bidi **69/0**, devtools **106/0**. Every total is exactly +4 over M62 — the four new Gate 0 tests, no other movement. The known `m12` probe-counter flake did not appear. M11 hashes unchanged (style + geometry, 1 passed each). Fuzz **2000/2000, 0 panics** (slowest 2,769 µs). True-no-default **70/47** (exit 101, expected); the failure set, normalized by test name, is byte-identical to the builder's list: **47/47** (saved as `~/workspace/m63-logs-v/true-nodefault-failed.txt`).

**No new BiDi method.** Auto-arm is behaviour on the existing `addIntercept`, so the COMPATIBILITY count stays 35; only the M60 clause gains an M63 note.

**Follow-ups carried (not folded in):** user-context-scoped intercepts — there is no `userContexts` param in the spec (`AddInterceptParameters` has only `phases`/`contexts`/`urlPatterns`), so this needs a spec decision, not a Veyra extension. The spec-faithful global cache default (M62 deviation (e)) is still open — M63's auto-arm is intercepts-only. A CDP-side gate proving the M62 deviation-(b) side effect (CDP `Network.setCacheDisabled` subresource bypass) is still code-traced, not gate-proven.
