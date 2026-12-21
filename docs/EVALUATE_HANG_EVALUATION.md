# M130 — evaluate hang on a pre-existing tab — Evaluation

**Milestone:** M130 — A1: `page.evaluate` Playwright HANGs on a pre-existing tab (no `executionContextCreated` replay on `Runtime.enable`)
**Plan:** `docs/M130_PLAN.md`
**Status:** BUILDER DONE — gate green, negative control green, utility probe green, worker gates green, full battery + regressions + probes + jscompat green; awaiting parent verification (§7)
**Builder logs:** `~/workspace/m130-logs/` (drivers copied from `m129-logs-v/`, `L=` updated in all 4, diffs verified = only `L=`)

## §0. Summary

Testing #2 finding A1: `page.evaluate` Playwright HANGs (>20 s)
on a tab whose navigation/frame Playwright never saw. Root cause,
proven by the daily research and re-verified from code by the
builder: Playwright's `evaluate` waits on a promise for the
main-world execution context, resolved only by
`Runtime.executionContextCreated` — but Veyra sent that event
exactly once, at attach time, before Playwright had a listener
(registered only in the `.then()` of `Page.getFrameTree`) and
before the frame existed in its frameManager, so the event died
twice. `Runtime.enable` only set a flag and never replayed
existing contexts, violating the CDP contract verbatim (V8
`js_protocol.pdl`, Runtime `command enable`): *"When the
reporting gets enabled the event will be sent immediately for
each existing execution context."* The fix is CDP-server-only:
`Runtime.enable` now replays `executionContextCreated` —
created-only, main world first then each isolated world — on
the `false → true` transition only. No engine change, no BiDi
change, no new CDP method, no change to the attach-time event
or to the `ContextsRecreated` navigation arm. This is the LAST
item of the eight-findings chain (El 2026-11-22 20:07 WIB "Gas
semua, urutan lo").

## §1. Problem and evidence

- Testing #2 audit matrix (10/10, watchdog 20 s): A
  Playwright-navigated tab OK 60 ms; B pre-existing blank tab
  HANG 20,004 ms; C1 BiDi-navigated + connected BEFORE the
  navigation OK 57 ms; C2 BiDi-navigated + connected AFTER
  HANG 20,001 ms; D raw CDP `Runtime.evaluate` OK; E raw BiDi
  `script.evaluate` OK. Parent (M122) independently reproduced
  the B and C2 shapes.
- Playwright side (1.65.0, vendored `coreBundle.js` + `crPage.ts`
  tag v1.65.0, research §2a–2b): `Frame.mainContext()` /
  `utilityContext()` wait on `data.contextPromise`, a
  `ManualPromise` resolving only on `frame.contextCreated`;
  `_onExecutionContextCreated` drops the event silently when
  the frame does not exist yet (`if (!frame …) return`);
  `_addRendererListeners()` (which registers the
  `executionContextCreated` listener) runs only inside the
  `.then()` of `Page.getFrameTree`.
- Veyra side (`crates/veyra-devtools/src/server.rs`, builder
  re-verified from code): `attach_session` (:1200-1234)
  emits ONE `executionContextCreated` as extra text after the
  `Target.attachToTarget` response (:2480) or right after
  `Target.attachedToTarget` in `setAutoAttach` (:2291-2311) —
  before Playwright sends getFrameTree, let alone receives its
  response. `Runtime.enable` (:3468-3474 pre-M130) only set
  `session.runtime_enabled = true` and returned `vec![]`.
- Why the other paths behave as they do (research §2e–2f,
  confirmed by the builder's reads): goto heals because
  `ContextsRecreated` fires after the listener exists and the
  frame exists; raw CDP passes because `Runtime.evaluate`
  never waits on a context event; BiDi is unaffected because
  it resolves the stable realm id `realm-{tab}`
  (`dispatch.rs:500`); workers (M120) pass because
  `_initializeWorker` registers a one-shot
  `executionContextCreated` listener synchronously inside the
  `attachedToTarget` handler, before sending `Runtime.enable`.

## §2. Design

### §2.1 The replay shape already existed — factored, created-only

`context_recreated_texts` (`server.rs:4791` post-M130) used
to own the `created` closure inline. The builder factored it
into `context_created_texts` (`server.rs:4748`): one
`executionContextCreated` for the main world (`name: ""`,
`isDefault: true`, `type: "default"`), then one per isolated
world in `session.worlds` (`name: world`, `isDefault: false`,
`type: "isolated"`), with the same `CdpEvent::for_session` /
`CdpEvent::new` split on `Some`/`None` session id.
`context_recreated_texts` is now `vec![destroyed]` +
`context_created_texts(...)` — the navigation arm's event
bytes and order are unchanged (destroyed, created main,
created worlds), verified by the full regression run (§4).
The enable replay is created-only by construction: the
contexts still exist, so emitting a `destroyed` for them
would be a lie.

### §2.2 Idempotency — `false → true` only (plan §2.2, as settled)

The `Runtime.enable` arm (`server.rs:3503`) replays only
when `runtime_enabled` goes from `false` to `true`. A second
`enable` while already enabled returns `Ok((json!({}), vec![]))`
before any engine round-trip (no replay, no flag change).
`Runtime.disable` (`:3551`) only clears the flag, so a later
re-enable replays again — the shape Playwright's own WebView
workaround relies on. The gate's check 4 pins this at the
protocol level (§4.1).

### §2.3 Worker sessions — replay for all, tripwire green

`attach_session` marks worker sessions `is_worker = true`.
The builder replayed for ALL sessions with no special-casing
(plan §2.3): the worker's one-shot listener is already
consumed by the attach-time event, so the second `created`
should be ignored. The tripwire held: the CDP worker gate
4/4 and both BiDi worker gates 6/6 + 6/6 stayed green (§4.3),
so no scoping to non-worker sessions was needed.

### §2.4 How the enable arm resolves (target_id, url) — plan §2.5, resolved

- `target_id`: `self.require_target(&session_key)?` — errors
  for the browser level (no target), exactly as before.
  The session id for the event shape comes from the key
  itself: `SessionKey::Named(id)` → `Some(id)`,
  `SessionKey::Default` → `None` (the `CdpEvent::new`
  shape, like the `ContextsRecreated` arm's `None` case).
- `url` (for `origin` + `frameId`): read LIVE from the
  engine via `self.state.actor.get_target(target_id).await`
  — the same source `Target.getTargetInfo` uses — so a
  worker session's script URL resolves too
  (`target_info_for` handles worker ids, `actor.rs:1855`:
  worker targets first, then tab lookup). Nothing is
  fabricated: if the target is gone (`Some(None)`), the
  flag is still set but nothing is replayed (no live
  context to report); if the engine is shutting down
  (`None`), the arm returns the same `INVALID_REQUEST`
  error other arms use.
- The flag is set only AFTER the URL is resolved (a
  shutdown error leaves the old state untouched).
- The default page session IS covered: `default_session`
  exists for `ConnKind::Page(target_id)` connections
  (`server.rs:1162-1163`) — a client connected directly to
  `/devtools/page/{id}` — and `Runtime.enable` on it
  resolves to `SessionKey::Default`. A new immutable
  accessor `fn session(&self, key)` (`server.rs:1537`,
  mirroring `session_mut`) was added for the flag read and
  the post-await session read.
- Ordering is safe by construction (plan §2.4): Playwright
  sends `Page.getFrameTree` BEFORE `Runtime.enable` in the
  same `_initialize` batch, and Veyra processes commands
  serially per connection — when the replay arrives, the
  listener IS registered AND the frame EXISTS.

### §2.5 A finding the gate caught: the connect-time event

While writing check 4, the builder found (via a scratch
probe, `diag-m130-enable-probe.mjs`, deleted after use)
that a page WS connection ALREADY receives one
`Runtime.executionContextCreated` at connect time —
`run_connection` (`server.rs:5578-5605`) sends it
immediately for the default session ("the context exists
from the moment the session is established, and clients
may evaluate without waiting for another event"). The
probe showed enable #1 producing TWO identical events
(the connect-time one + the replay) — the implementation
was correct, the gate's baseline was wrong: it snapshotted
before the connect-time event arrived. The gate now
settles 500 ms after WS open before snapshotting the
baseline (comment in the script). Two notes, recorded
not fixed: (1) Playwright never sees the connect-time
event — it connects to the browser endpoint and attaches
via `Target.attachToTarget`, whose one event arrives too
early and dies; the hang mechanism stands. (2) The
connect-time event carries `origin: ""` (hardcoded),
while the replay carries the real `origin_of(url)` —
a pre-existing inconsistency, out of scope for M130.

## §3. Implementation

All in `crates/veyra-devtools/src/server.rs` (no engine,
no BiDi, no new CDP method):

- `fn session(&self, key: &SessionKey) -> Option<&Session>`
  (`:1537`) — immutable accessor mirroring `session_mut`.
- `fn context_created_texts(session_id, session, target_id, url)`
  (`:4748`) — the factored created-only replay.
- `fn context_recreated_texts` (`:4791`) — now
  `vec![destroyed]` + `context_created_texts(...)`;
  navigation behavior unchanged.
- `"Runtime.enable"` arm (`:3503`) — transition-only replay
  (§2.2, §2.4); `"Runtime.disable"` (`:3551`) — clears the
  flag only, comment updated.
- One gate script,
  `crates/veyra-devtools/tests/client/playwright-evaluate-preexisting.mjs`
  (268 lines, in the `playwright-*.mjs` glob).
- **No engine test.** There is no unit-test harness for
  `dispatch` (no `mod tests` in `server.rs`; the devtools
  tests are the driver scripts in `tests/client/`), so a
  unit test would need a new harness — which the plan
  forbids. The driver gate is the proof, and check 4 pins
  idempotency at the protocol level (first enable → exactly
  1 created, second → 0, disable + re-enable → exactly 1
  with the SAME context id).

## §4. Gates

### §4.1 Gate 1 — evaluate on a pre-existing tab, permanent regression (CDP)

`crates/veyra-devtools/tests/client/playwright-evaluate-preexisting.mjs`
— spawns `veyra both --cdp-port 0 --bidi-port 0`, connects
Playwright via `connectOverCDP`, uses the ONE blank startup
tab WITHOUT navigating it. Every evaluate races a 10 s
watchdog (a hang is a recorded failure, not a stuck script).
8 checks (plan §4.1 checks 1–5, plus 0/0b preconditions and
4b — evaluate-after-double-enable, part of check 4):
0. a pre-existing page is present; 0b. it is blank
(`about:blank`); 1. `page.evaluate(() => 1)` resolves;
2. `page.evaluate(() => document.title)` resolves (`''`);
3. after `goto` to the loopback fixture (marker read) and
back to `about:blank`, evaluate still resolves (the replay
must not break the normal navigation path — `ContextsRecreated`
still fires destroyed + created); 4. idempotency at the
protocol level on a RAW CDP session to the same page target
(its own default session, its own context id): first enable
→ exactly 1 created (main world, `isDefault: true`,
`name: ""`); second enable → 0 new; `disable` + `enable` →
exactly 1 new with the SAME context id; 4b. Playwright
evaluate still resolves after the double enable (no context
churn); 5. a SECOND Playwright connection to the same server
(fresh attach, its own sessions) also evaluates on the
pre-existing tab.
**Results (own runs, debug binary): 8/8** (`gate-cdp.log`;
restore re-run 8/8, `gate-cdp-restore.log`).
**Negative control (REQUIRED): 4/8 on the unmodified tree**
(`gate-cdp-negctl.log`) — the replay disabled with a
one-line sed (`context_created_texts(...)` → `Vec::new()`,
flag-setting untouched = exactly the pre-M130 behavior),
rebuilt debug: checks 1–2 FAIL by 10 s timeout (the hang,
`timeout after 10000ms`), check 4 FAILS (first=0, second=0,
third=0 — no replay at all), check 5 FAILS by timeout.
Check 3 PASSES there (goto heals — recorded honestly, not a
regression signal, it is the mechanism). Check 4b PASSES
there too — honestly: check 3's navigation had already
taught Playwright the context, so the double enable had
nothing left to break; on the fixed tree 4b passes for the
right reason (no churn). The fixed file was restored
(byte-identical, verified by `diff` against the backup
`~/workspace/m130-logs/server-fixed.rs`), the debug binary
rebuilt, and the gate re-run: **8/8** again.

### §4.2 Gate 2 — utility-world contrast probe (record, do not assume)

Scratch probe `diag-m130-utility-probe.mjs` (deleted after
use; logs kept), run against the FIXED tree and the
UNMODIFIED tree (same sed-disable + rebuild as §4.1):
- **Fixed tree** (`probe-utility-fixed.log`):
  `page.$('body')` on the pre-existing tab resolves in
  1,576 ms; `Page.createIsolatedWorld {worldName:'utility'}`
  emits 1 created event (context id 2, matching the reply's
  `executionContextId` 2); `Runtime.evaluate` with that
  context id returns `1+1` = 2.
- **Unmodified tree** (`probe-utility-negctl.log`):
  `page.$('body')` HANGS (timeout after 10,003 ms) — the
  second hang shape the research predicted, healed by the
  fix (1,576 ms fixed). But the utility-world evaluate
  RESOLVES (= 2) on the unmodified tree — the prediction
  confirmed: `createIsolatedWorld` is sent after the
  listener is registered and Veyra emits its event after
  the response, so isolated-world contexts were never
  affected by the attach-time miss. No second hang shape
  the fix does not cover — no scope expansion needed.

### §4.3 Gate 3 — worker gates, the §2.3 tripwire (explicit runs)

- CDP worker gate `playwright-worker-cdp.mjs`: **4/4**,
  exit 0 (`gate-worker-cdp.log`, `{"ok":true,"failures":[]}`).
- BiDi `puppeteer-worker-realms-bidi.mjs`: **6/6**, exit 0
  (`gate-worker-bidi.log`).
- BiDi raw `raw-worker-realms-bidi.mjs`: **6/6**, exit 0
  (`gate-worker-raw-bidi.log`).
Replay-for-all stands; no worker scoping needed.

## §5. Deviations

1. **The first gate run was 7/8, not 8/8 — and the gate was
   wrong, not the engine.** Check 4 counted 2 created events
   on the first enable. The scratch probe proved the
   implementation correct: the second event was the
   pre-existing connect-time event from `run_connection`
   (§2.5), arriving between the WS-open resolve and the
   baseline snapshot. The gate was fixed (500 ms settle
   after open before snapshotting), not the engine — the
   M112 precedent. Re-run: 8/8.
2. **No engine test** (§3) — no trivial seam; the plan's
   condition was not met. The driver gate is the proof,
   with idempotency pinned at the protocol level (check 4).
3. **No serializer/engine/BiDi change** — CDP-server-only,
   as planned. No `Page.frameNavigated` replay, no change
   to `attach_session` or `ContextsRecreated`.

## §6. Follow-ups

- The connect-time event's hardcoded `origin: ""`
  (§2.5) — a pre-existing inconsistency (the replay
  carries the real origin); a raw page-connection client
  sees `""` where a flat-mode session sees the real origin.
  Follow-up, not M130.
- The worker-realms listing flake, first observed in the
  M129 parent regression run (isolated re-run 6/6) — a
  missed-event shape under load, adjacent to M130's
  territory but a different mechanism (subscribe-time
  backfill vs `Runtime.enable` replay); watch whether it
  recurs.
- M128 follow-ups carried: real `ErrorEvent` constructor;
  timer/inline-handler `window.onerror`; M96
  `exceptionDetails` line/column (0,0) → `JsError.line` /
  `column`; `location.hash` setter,
  `location.assign` / `replace` / `reload`.
- `outerHTML` setter (M129 follow-up).

## §7. Parent verification

**Verdict: M130 DONE and verified. The parent re-read the
code, re-ran the builds and the gate from its own shell,
read the builder's negative-control and probe logs in full,
and re-ran every suite. Every number below is the parent's
own, unless marked "builder".**

### §7.1 Code read (parent)

- `Runtime.enable` arm (`server.rs:3503`): reads
  `already_enabled` from the new `session()` accessor
  FIRST and returns `Ok((json!({}), vec![]))` before any
  engine round-trip — a second enable is silent, exactly
  as the plan settled. Only then does it resolve the URL
  live via `actor.get_target(target_id)` (the same source
  `Target.getTargetInfo` uses), and only AFTER that does it
  set `runtime_enabled = true` — so a shutdown error
  (`None` → `INVALID_REQUEST`) leaves the old state
  untouched, and a gone target (`Some(None)`) still sets
  the flag but replays nothing. The replay is
  `context_created_texts(session_id, session, target_id,
  &url)`.
- `context_created_texts` (`:4748`): the factored created
  closure — main world (`name: ""`, `isDefault: true`,
  `type: "default"`) then one per world in
  `session.worlds`, with the `CdpEvent::for_session` /
  `CdpEvent::new` split on `Some`/`None` session id.
  Created-only by construction (the contexts still
  exist — a `destroyed` would be a lie).
- `context_recreated_texts` (`:4791`): now
  `vec![destroyed]` + `context_created_texts(...)` — the
  parent read the tail: the navigation arm's event bytes
  and order (destroyed, created main, created worlds)
  are unchanged.
- `Runtime.disable` (`:3551`): only clears the flag, so
  re-enable replays again — the shape Playwright's own
  WebView workaround relies on.
- `fn session()` (`:1537`): mirrors `session_mut`
  (`Browser → None`, `Default → default_session`,
  `Named(id) → sessions.get(id)`).
- The connect-time event (`run_connection`, `:5578-5605`)
  is real and carries the hardcoded `origin: ""` — the
  §2.5 follow-up is accurate, and it is out of scope here.
- Default page session coverage: the arm resolves
  `target_id` via `require_target` and the session id
  from the key (`Named → Some`, `Default → None`) — the
  parent traced it; no fabrication path exists (a missing
  target replays nothing, a shutdown errors).

### §7.2 Gate (parent's own run)

- `playwright-evaluate-preexisting.mjs`: **8/8, exit 0**
  (`gate-cdp.log`), debug binary. All eight checks,
  including check 4 (protocol-level idempotency: first
  enable → exactly 1 created, second → 0, disable +
  re-enable → exactly 1 with the SAME context id) and
  check 5 (second Playwright connection evaluates).
- Negative control (builder's log, read in full by the
  parent): **4/8** (`gate-cdp-negctl.log`) with the EXACT
  hang symptoms — checks 1, 2, 5 FAIL by 10 s timeout
  (`timeout after 10000ms: evaluate () => 1` etc.),
  check 4 FAILS with `first=0 (main=false, id=null)
  second=0 third=0 (id=null)` (no replay at all), checks
  3 and 4b PASS (goto heals — recorded honestly in the
  eval, not a regression signal). The fixed file was
  restored byte-identical (parent re-diffed
  `server-fixed.rs` against the tree: identical) and the
  gate re-run 8/8 (`gate-cdp-restore.log`, builder).
- Utility-world probe (builder's logs, read by the
  parent): fixed tree `page.$('body')` resolves in
  **1,576 ms**, unmodified tree HANGS (**timeout after
  10,003 ms**) — the second hang shape the research
  predicted, healed by the fix. The utility-world
  evaluate resolves (= 2) on BOTH trees — the
  `createIsolatedWorld` path was never affected. No
  second hang shape the fix does not cover; no scope
  expansion was needed.
- Worker gates (builder's logs): CDP **4/4**
  (`{"ok":true,"failures":[]}`), BiDi **6/6**, raw BiDi
  **6/6** — replay-for-all stands, no worker scoping.

### §7.3 Builds

Debug + release exit 0, 3 warnings each — all
"variable does not need to be mutable", identical to
the pre-existing set (parent re-ran both with a
touched `server.rs` and compared the warning list;
no build log files were saved by the builder — the
eval §8 states the builds without naming files, a
doc gap, not a verification gap).

### §7.4 Battery (parent, attempt 2)

- Attempt 1: killed by a VM restart 46 s into default.
  Discarded per the no-partial-tally rule; attempt 2
  re-run from scratch.
- Attempt 2, complete, exit 0, CLEAN as-run (no flakes
  at all): **default 1574/0, realtext 1594/0,
  nodefault 1574/0, stub 52/0, TND 73/47, fuzz
  2000/2000** (slowest 17,603 µs #0), **M11 ✓✓**,
  **cross-check 4867/47** — exactly the M129 baseline,
  exactly the builder's numbers.
- TND failure NAMES byte-identical to M129 (47/47).

### §7.5 Regressions / raw / Gate 3 (parent)

- Regressions: **152/152, clean as-run** — 151 + the
  new M130 script, zero failures. The M129
  worker-realms listing flake did NOT recur here.
- Raw: **14/14**, exit 0. Gate 3: **23/23**, exit 0.

### §7.6 Probes + jscompat (parent)

- Modern probes **11/11 both drivers**
  (`probe-bidi.log`, `probe-cdp.log`). Old probe **3/3
  as-run** (wiki goto 8,784 ms, innerText 109,512,
  textContent 146,808 — clean this time; the builder's
  screenshot-timeout flake did not recur).
- JS-compat **72/0/6 both paths, exit 0** — unchanged
  by M130, as predicted. Remaining 6: classList,
  firstElementChild, import.meta.resolve, import maps,
  cross-origin modules, navigator.userAgent/platform.

### §7.7 Deviations adjudicated

1. **The first gate run was 7/8 — and the gate was
   wrong, not the engine (eval §5.1) — accepted, and
   the parent verified the mechanism independently.**
   Check 4 counted 2 created events on the first
   enable; the second was the pre-existing connect-time
   event from `run_connection` (§7.1), arriving between
   WS-open and the baseline snapshot. The gate now
   settles 500 ms after open before snapshotting. The
   engine was not touched (M112 precedent). The parent's
   own 8/8 run used the corrected gate.
2. **No engine test (eval §5.2) — accepted.** There is
   no unit-test harness for `dispatch` (no `mod tests`
   in `server.rs`), and the plan forbids a new harness.
   The driver gate is the proof, and check 4 pins
   idempotency at the protocol level (first → 1,
   second → 0, re-enable → 1 with the same id). This
   is the honest shape: M130 is a server-behavior
   fix, and its contract is a wire contract.
3. **No serializer/engine/BiDi change — as planned.**
   CDP-server-only.

### §7.8 Follow-ups (carried)

- The connect-time event's hardcoded `origin: ""`
  (§2.5) — a raw page-connection client sees `""`
  where a flat-mode session sees the real origin.
- The worker-realms listing flake, first observed in
  the M129 parent regression run (did NOT recur in
  the M130 parent regression run) — watch whether it
  recurs; it is a missed-event shape under load,
  adjacent to M130's territory but a different
  mechanism (subscribe-time backfill vs
  `Runtime.enable` replay).
- M128 follow-ups carried: real `ErrorEvent`
  constructor; timer/inline-handler `window.onerror`;
  M96 `exceptionDetails` line/column (0,0) →
  `JsError.line`/`column`; `location.hash` setter,
  `location.assign`/`replace`/`reload`.
- `outerHTML` setter (M129 follow-up).
- **The chain is closed.** All eight Testing findings
  are fixed and verified: M123 keep-alive, M124
  URL.href fragment, M125 location.href setter, M126
  click-to-focus, M127 G2 race, M128 window.onerror,
  M129 page.content, M130 evaluate hang. Per the
  standing rule, the next milestone choice opens again
  only once the chain is done — it is done now. The
  choice is El's: the remaining known gaps are the
  six JS-compat DEFERRED items (classList,
  firstElementChild, import.meta.resolve, import maps,
  cross-origin modules, navigator.userAgent/platform),
  the M79 Playwright-protocol item (parked by El),
  fault isolation (parked by El), Bab IV measurements
  (excluded by El), and the carried follow-up list
  above.

## §8. Logs

- Builder logs: `~/workspace/m130-logs/` (builds, gates, battery, regressions,
  raw, gate3, probes, jscompat).
- Builds: debug + release exit 0, 3 pre-existing warnings each.
- Gate: CDP 8/8 (`gate-cdp.log`); negative control 4/8
  (`gate-cdp-negctl.log`); restore re-run 8/8
  (`gate-cdp-restore.log`).
- Utility probe: fixed tree (`probe-utility-fixed.log`),
  unmodified tree (`probe-utility-negctl.log`).
- Worker gates: CDP 4/4 (`gate-worker-cdp.log`), BiDi 6/6
  (`gate-worker-bidi.log`), raw BiDi 6/6
  (`gate-worker-raw-bidi.log`).
- **Final tallies (parent-verified M129 baselines, all matched exactly —
  no engine test added, so no count moved):** battery
  **1574/1594/1574/52**, TND **73/47** (exit 101, pre-existing),
  fuzz **2000/2000** (slowest 15,328 µs #0), M11 ✓✓,
  cross-check **4867/47**; regressions **152/152** (151 + the
  new M130 script, fail=0); raw **14/14**; Gate 3 **23/23**;
  probes **11/11 both** (all 11 sites, `firstFailure: null`);
  old probe **3/3 effective** — as-run 2/3: Wikipedia
  `screenshot` timed out at 10 s (`page.screenshot: Timeout
  10000ms exceeded`, waiting for fonts; goto 9,187 ms, title
  6,340 ms, body OK — innerText 109,512, textContent 146,808);
  isolated re-run clean 3/3 (wiki goto 9,082 ms, textContent
  146,808), a transient/load flake, not a regression; jscompat
  **72/0/6 both paths**, exit 0 (BiDi + CDP identical;
  deferred: classList, firstElementChild, import.meta.resolve,
  import maps, cross-origin modules, navigator.userAgent/platform).
- **Parent verification tallies (own runs, see §7):**
  builds debug + release exit 0, 3 pre-existing warnings
  each; gate CDP **8/8** (own run); battery attempt 2
  **1574/1594/1574/52** clean as-run, TND 73/47 (failure
  names identical to M129), fuzz 2000/2000 (slowest
  17,603 µs #0), M11 ✓✓, cross-check **4867/47**;
  regressions **152/152** clean as-run; raw **14/14**;
  Gate 3 **23/23**; probes **11/11 both**; old probe **3/3
  as-run** (wiki goto 8,784 ms, innerText 109,512,
  textContent 146,808); jscompat **72/0/6 both, exit 0**.
  Parent logs: `~/workspace/m130-logs-v/` (battery
  attempt 2 + gate; attempt 1 killed by a VM restart
  46 s into default, discarded).
