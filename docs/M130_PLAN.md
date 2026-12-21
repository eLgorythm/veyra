# M130 — A1: `page.evaluate` Playwright HANGs on a pre-existing tab (no `executionContextCreated` replay on `Runtime.enable`) (2026-11-23)

## §0. Summary

Testing #2 finding A1 / Testing #3 G2's sibling: `page.evaluate`
Playwright HANGs (>20 s, until the caller's 30 s default timeout)
on a tab whose navigation/frame Playwright never saw — a blank
pre-existing tab, or a BiDi-navigated tab connected to AFTER the
navigation. Root cause, proven by the daily research
(`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-11-23-evaluate-hang-m130.md`,
read it first): Playwright's `evaluate` waits on a promise for
the main-world execution context, which only resolves when
`Runtime.executionContextCreated` arrives — but Veyra sends
that event exactly once, at attach time, before Playwright has
a listener and before the frame exists, so the event dies
twice. `Runtime.enable` only sets a flag and never replays
existing contexts, violating the CDP contract verbatim
(V8 `js_protocol.pdl`, Runtime `command enable`): *"When the
reporting gets enabled the event will be sent immediately for
each existing execution context."* Fix: replay
`executionContextCreated` for the session's existing contexts
(main world first, then its isolated worlds) on the
`false → true` transition of `Runtime.enable`. CDP-server-only:
no engine change, no BiDi change, no new CDP method. This is
the LAST item of the eight-findings chain (El 2026-11-22
20:07 WIB "Gas semua, urutan lo"); when M130 is DONE and
verified, the chain is complete and the choice opens again.

## §1. Problem + evidence

### §1.1 The hang, measured (Testing #2 audit matrix, 10/10, watchdog 20 s)

- A: Playwright-navigated tab — evaluate OK, 60 ms.
- B: pre-existing blank tab — HANG, 20,004 ms.
- C1: BiDi-navigated tab + Playwright connected BEFORE the
  navigation — OK, 57 ms (the hang is about MISSED events,
  not which protocol navigated).
- C2: BiDi-navigated tab + Playwright connected AFTER — HANG,
  20,001 ms.
- D: raw CDP `Runtime.evaluate` OK on the same tabs.
- E: raw BiDi `script.evaluate` OK.
- Parent (M122) independently reproduced the B and C2 shapes.

### §1.2 The mechanism, both sides read from source (research note §2)

**Playwright side** (playwright-core 1.65.0, vendored
`coreBundle.js` + `crPage.ts` tag v1.65.0, read from GitHub):

- `Frame.mainContext()` / `utilityContext()` wait on
  `data.contextPromise`, a `ManualPromise` that only
  resolves when `frame.contextCreated(world, context)` is
  called. `page.evaluate` → `Frame.evaluate` → waits on
  the main context. If `contextCreated('main', …)` never
  fires, the promise never resolves → hang until the
  caller's timeout.
- `_onExecutionContextCreated` (`crPage.ts:1382-1410`):
  looks up the frame via
  `frameManager.frame(auxData.frameId)` — **if the frame
  does not exist yet, the event is silently dropped**
  (`if (!frame …) return`). `auxData.isDefault` →
  world `'main'`; a name matching the utility world →
  `'utility'`; then `frame.contextCreated(worldName, context)`.
- `_addRendererListeners()` (`crPage.ts:853`) — which
  registers the `Runtime.executionContextCreated`
  listener — is only called inside the `.then()` of
  `Page.getFrameTree` (`:935-941`). Before the getFrameTree
  response arrives, the event has no listener.
- `_initialize` (`:883-1133`) sends `Page.enable`,
  `Page.getFrameTree`, `Log.enable`,
  `Page.setLifecycleEventsEnabled`, **`Runtime.enable`**,
  etc. in ONE batch — and waits for
  `_firstNonInitialNavigationCommittedPromise` (`:1104`).

**Veyra side** (`crates/veyra-devtools/src/server.rs`,
parent-verified from code 2026-11-23):

- `attach_session` (`:1200-1234`) emits ONE
  `executionContextCreated` (fresh per-session
  `context_id` minted at `Session::new`, `isDefault: true`,
  `frameId` from the target) as extra text AFTER the
  `Target.attachToTarget` response (`:2480`) or right after
  `Target.attachedToTarget` in `setAutoAttach`
  (`:2291-2311`). That event reaches Playwright BEFORE
  Playwright has sent getFrameTree, let alone received its
  response and registered the listener. **It dies twice:**
  (1) no listener yet (`CRSession` is an EventEmitter
  without buffering — an event with no listener is lost;
  inferred from the EventEmitter pattern + observed
  behavior, NOT read line-by-line from `crConnection.ts`
  — label it as inference, research §5); (2) even with a
  listener, no frame exists in the frameManager yet
  (`_handleFrameTree` has not run), so the handler
  returns early.
- **`Runtime.enable` (`:3468-3474`) only sets a flag:**
  `session.runtime_enabled = true`, returns `vec![]` —
  it NEVER replays contexts that already exist. The
  comment above it says "only record the client's
  interest on this session."

### §1.3 Why the other paths behave the way they do

- **Goto heals it:** after Playwright navigates, Veyra
  emits `ContextsRecreated` (destroyed + created for the
  main world + all isolated worlds) — the listener IS
  registered by then, the frame EXISTS → `contextCreated('main')`
  → the promise resolves → evaluate works. Exactly the
  M122 observation.
- **Raw CDP passes:** `Runtime.evaluate` does not wait
  on any context event — the evaluate arm evaluates
  directly in the tab runtime. Its path never uses
  Playwright's context model.
- **BiDi is NOT affected:** BiDi evaluate resolves the
  stable realm id `realm-{tab}` (`dispatch.rs:500`,
  `parse_script_target` `:626-633`) — it never has to
  "learn" a realm from an event. M130 is a
  **CDP-server-only** fix.
- **Workers (M120) pass, pages do not:** `_initializeWorker`
  (`crPage.ts:1527-1541`) registers
  `session.once('Runtime.executionContextCreated', …)`
  **synchronously inside the `Target.attachedToTarget`
  handler**, before sending `Runtime.enable`. Veyra's
  worker attach-time event arrives in the same batch
  right after `attachedToTarget` — the listener is
  already installed, the event is caught. The page path
  delays listener registration until after the
  getFrameTree round-trip. This asymmetry is consistent
  with the M120 gates being green.

### §1.4 The contract

V8 `js_protocol.pdl` (source of the Runtime domain),
`command enable`, verbatim: *"Enables reporting of
execution contexts creation by means of
`executionContextCreated` event. When the reporting gets
enabled the event will be sent immediately for each
existing execution context."* Chrome does this replay.
Playwright itself expects it — `crPage.ts:1109-1131`
(the Android WebView workaround): *"Android WebView's
devtools endpoint sometimes acknowledges Runtime.enable
without replaying the pre-existing execution contexts."*
Playwright works around that case by repeating
disable/enable until the main context appears. Firefox
bug 1602083 (WONTFIX, "One should use WebDriver BiDi
these days") confirms the same expectation from
Mozilla's side. Veyra is the WebView-shaped endpoint
here — and the fix is to follow the contract, not to
add Playwright-specific behavior.

## §2. Design (as audited by the parent)

### §2.1 The replay shape already exists — reuse it, created-only

`context_recreated_texts(session_id, session, target_id, url)`
(`server.rs:4666-4716`) emits, per session:
`executionContextDestroyed` for the session's context id,
then `executionContextCreated` for the main world
(`name: ""`, `isDefault: true`, `type: "default"`), then
one `executionContextCreated` per isolated world in
`session.worlds` (`name: world`, `isDefault: false`,
`type: "isolated"`). It is used at `:5033` and `:5043`
(the `ContextsRecreated` navigation arm) — the destroyed
there is HONEST, because navigation really destroyed the
old contexts.

For `Runtime.enable` the replay must be **created-only**:
the contexts still exist, so emitting a `destroyed` for
them would be a lie — Playwright would destroy its main
context and then recreate it. The builder must factor the
`created` closure out of `context_recreated_texts` (or
add a small `context_created_texts` sibling with the same
event shape) and reuse it for the enable replay: main
world first, then each isolated world in `session.worlds`
(`Session.worlds: Vec<String>`, `:1076`, populated by
`Page.createIsolatedWorld` at `:4110-4111`). Do NOT
change `context_recreated_texts`'s navigation behavior.

### §2.2 Idempotency — replay ONLY on the `false → true` transition

The open decision from the research (§3) is settled
here by the parent: replay only when `runtime_enabled`
goes from `false` to `true`. A second `Runtime.enable`
while already enabled must NOT re-emit. Rationale: a
duplicate `executionContextCreated` for the same
context id makes Playwright's `_onExecutionContextCreated`
create a SECOND `FrameExecutionContext` and destroy the
first (research §3) — existing handles bound to the old
context would break, and the behavior on a second enable
is unverified in Chrome (the spec only speaks of "when
the reporting gets enabled"). `Runtime.disable` must
clear the flag so a later re-enable replays again
(matching Playwright's own WebView workaround, which
repeats disable/enable). The gate must assert this:
enable → enable again → evaluate still works and the
context id is unchanged (see §4.1 check 4).

### §2.3 Worker sessions — replay for all, M120 gate is the tripwire

`attach_session` marks worker sessions `is_worker = true`
(`:1205-1209`). The worker path already works because its
one-shot listener catches the attach-time event
(§1.3). A replay on a worker session's `Runtime.enable`
would send a second `created` for the same context id —
but the worker's once-listener is already consumed by the
first event, so the second should be ignored. Decision:
replay for ALL sessions (no special-casing), and let the
M120 CDP worker gate (4/4) be the tripwire — if it
regresses, scope the replay to non-worker sessions and
record why. The builder must run the worker gates
explicitly and report them.

### §2.4 Ordering is safe by construction

Playwright sends `Page.getFrameTree` BEFORE
`Runtime.enable` in the same `_initialize` batch, and
Veyra processes commands serially per connection — so
when the replay arrives, the listener IS registered AND
the frame EXISTS. Both gates from §1.2 close at once.
No sequencing change is needed on Veyra's side; do NOT
add sleeps, delays, or reordering.

### §2.5 What the enable arm needs

The current arm (`:3468-3474`) has `session_key` and
`self.session_mut(&session_key)`; the replay needs the
session's `target_id` and the target's current URL
(origin + `frameId`). Step 1 for the builder: find how
the server resolves (target_id, url) from a session —
the `ContextsRecreated` arm (`:5021-5045`) shows the
shape (iterate `self.sessions`, match
`session.target_id == Some(target_id)`, pass `&url`);
the enable arm must do the equivalent lookup for ITS
session, including the DEFAULT page session
(`self.default_session`) if `Runtime.enable` can arrive
on it. If the URL is not resolvable from the session,
say so in the eval doc and pick the closest honest
source — do NOT fabricate an origin.

### §2.6 Non-goals

- No engine change, no BiDi change, no new CDP method.
- No `Page.frameNavigated` replay on attach (the frame
  tree comes from `Page.getFrameTree`, which Playwright
  already calls — do NOT add a frameNavigated replay
  "while here"; it is a separate question with its own
  consumers).
- No change to `attach_session`'s attach-time event
  (it is still needed for clients that register their
  listener early, e.g. the worker path).
- No change to the `ContextsRecreated` navigation arm.
- Chrome's second-enable behavior is unverified —
  the transition-only rule (§2.2) is a design decision,
  recorded as such, not a claim about Chrome.

## §3. Implementation steps

1. Read `Runtime.enable` / `disable` (`:3468-3480`),
   `context_recreated_texts` (`:4666-4716`), the
   `ContextsRecreated` arm (`:5021-5045`), and the
   session/target lookup paths — resolve §2.5 first.
2. Factor the created-only replay (§2.1) and wire it
   into `Runtime.enable` on the `false → true`
   transition only (§2.2); `Runtime.disable` clears the
   flag. Replay for all sessions (§2.3).
3. Gates (§4.1): one CDP driver script (permanent
   regression), green on the fixed tree; negative
   control REQUIRED on the unmodified tree (hang with
   a watchdog — the audit matrix shape).
4. Probe the utility-world contrast (§4.2) and record
   the result — do NOT assume it.
5. Full verification battery (§4.3) on the final tree.
   **Never edit sources while the battery runs** (M121
   lesson).

## §4. Gates

### §4.1 Gate 1 — evaluate on a pre-existing tab, permanent regression (CDP)

- `crates/veyra-devtools/tests/client/playwright-evaluate-preexisting.mjs`
  (in the `playwright-*.mjs` glob). Connect Playwright
  via `connectOverCDP` to `veyra both` (or `devtools`)
  WITHOUT navigating — the server starts with ONE blank
  tab — then, on that pre-existing tab, assert —
  1. `page.evaluate(() => 1)` resolves (today: hangs
     >20 s; gate uses a 10 s watchdog and FAILS on
     timeout — a hang must be a recorded failure, not
     a stuck script).
  2. `page.evaluate(() => document.title)` resolves
     (a DOM read through the same main context).
  3. After a `page.goto` to the loopback fixture and
     back to `about:blank` (or a second evaluate on the
     same tab), evaluate still resolves — the replay
     did not break the normal navigation path.
  4. Idempotency: `page.context().newCDPSession(page)`
     (or a raw `Runtime.enable` on the same session)
     sent twice, then evaluate resolves AND the
     execution context id is unchanged across the two
     enables (read it from a raw `Runtime.evaluate`
     with `returnByValue: false` + the `result.objectId`
     or from the `executionContextCreated` events the
     session received — the builder picks the honest
     observable and records it; if no clean observable
     exists, the gate asserts evaluate-still-works
     after the double enable and the idempotency is
     asserted at the unit level instead — see §4.3).
  5. A SECOND Playwright connection to the same server
     (fresh attach) also evaluates on the pre-existing
     tab — the fix is per-attach, not per-process.
- Negative control: on the unmodified tree, checks 1–2
  FAIL by timeout (watchdog 10 s; the audit matrix
  measured 20,004 ms, so 10 s is a safe bound), check 5
  fails the same way. Record the exact timeouts in the
  eval doc. Check 3 is navigation-dependent and may
  pass on the unmodified tree (goto heals) — record
  that honestly; it is not a regression signal.

### §4.2 Gate 2 — utility-world contrast probe (record, do not assume)

The research (§4) PREDICTS — not verified — that the
utility context is already registered on a pre-existing
tab, because `Page.createIsolatedWorld` is sent after
the listener is registered and Veyra emits its event
after the response. The builder must probe, on the
FIXED tree, whether `page.$` (which goes through
`adoptElementHandle` → waits on `mainContext()`) also
hangs on the unmodified tree and works on the fixed
tree, and whether a utility-world evaluate resolves on
the unmodified tree. Add the probe results to the eval
doc §6; if the probe finds a second hang shape the fix
does not cover, that is a follow-up, not a scope
expansion — do NOT widen the milestone mid-build.

### §4.3 Gate 3 — full parent verification suite (parent runs these)

Builds debug + release exit 0 (warnings = the 3 pre-existing
only); battery default/realtext/nodefault/stub/TND/fuzz/M11;
regressions; raw; Gate 3; modern probes 11/11 both drivers;
old probe 3/3 as-run. **Battery tallies:** if the builder adds
engine tests, the tallies move by exactly that count × 3 phases
(same discipline as M122–M129) — report the exact numbers; if
the delta differs, stop and investigate. If no engine tests
are added, tallies must match M129 exactly
(1574/1594/1574/52, cross-check 4867/47 — M129 parent
verification pending at draft time; adjust if the parent
tally differs). Regressions move 151 → **152** (the one new
CDP script) — verify the count, do not wave it through.
**JS-compat cross-check:** expect 72 pass / 0 fail / **6
deferred** — unchanged from M129. If the count differs, stop
and investigate.
**M120 worker gates are the tripwire for §2.3:** the CDP
worker gate (4/4) and the BiDi worker gates (6/6 + 6/6)
must stay green; if the CDP worker gate regresses, scope
the replay to non-worker sessions per §2.3 and re-run.

## §5. Risks

- **The replay must not double-fire on navigation.**
  After a `Runtime.enable` replay, a later navigation
  still emits `ContextsRecreated` (destroyed + created)
  — Playwright handles that (it replaces contexts on
  navigation). The gate's check 3 is the tripwire. If
  check 3 fails, the replay and the navigation arm are
  interacting — stop and diagnose, do not weaken the
  gate.
- **The default page session.** If `Runtime.enable`
  can arrive on the default session (no session id),
  the replay must work there too, with the event
  shape the default session uses (`CdpEvent::new`,
  no session id — see `context_recreated_texts`'s
  `None` arm). If the builder finds the default
  session cannot receive `Runtime.enable`, record that
  finding with the code reference — do not leave it
  unprobed.
- **A second client attaching later.** Check 5 covers
  it: each attach mints its own session + context id
  (`attach_session`), so each attach's enable replays
  ITS contexts. If check 5 fails, the session scoping
  is wrong — stop and diagnose.
- **Timeouts in the gate.** The gate MUST have a
  watchdog (10 s) on every evaluate — a hung evaluate
  with no watchdog is a stuck CI run, not a test.

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§137**, ARCHITECTURE **§3.133**.
Eval doc: `docs/EVALUATE_HANG_EVALUATION.md` (§§0–6 builder,
§7 parent, §8 logs). Builder logs `~/workspace/m130-logs/`;
parent logs `~/workspace/m130-logs-v/`. **Builder logs live in
`m130-logs/`, NEVER in `m130-logs-v/`.** Copy ALL drivers from
`~/workspace/m129-logs-v/` and update the hardcoded `L=` in
EVERY one FIRST, then diff all of them against the previous
milestone's. The `L=` line is `L=$HOME/workspace/m130-logs` —
read the `grep ^L=` output itself before running suites
(M119/M120/M121/M122 lesson).

## §7. [PARENT — to be written by the parent agent]

## §8. [LOGS — builder fills in paths + commands]
