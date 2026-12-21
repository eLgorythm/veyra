# M127 — G2: `evaluate` of a still-pending Promise right after `goto` (2026-11-23)

## §0. Summary

Testing #3, finding G2: evaluating a Promise-returning expression
immediately after `page.goto()` threw `page.evaluate: Execution
context was destroyed, most likely because of a navigation` —
while the same evaluate 300 ms later worked, and a synchronous
evaluate right after goto worked. **The message was a lie: no
context was destroyed.**

The fix is CDP-only and four lines: the CDP `Runtime.evaluate`
and `Runtime.callFunctionOn` arms (page + worker) now pass a
real-time wait — `CDP_AWAIT_WAIT` = 30 s, symmetric with BiDi's
`BIDI_AWAIT_WAIT` since M105 — instead of `None` (the
fast-error path). No engine change, no event-ordering change,
no BiDi change.

**The BiDi half of G2 does not exist.** The raw-BiDi repro and
the Puppeteer/BiDi repro both PASS on the unmodified tree
(§2.4, verbatim captures). The Testing #3 table's "BiDi ✗"
and the "fails in all 4 driver modes" note trace to
`diag-both7`: all four of its modes run a Playwright **CDP**
`page.evaluate` on `veyra both` and vary only BiDi-client
presence — the failing evaluate was always the CDP one. The
BiDi gate in §4.1 pins already-correct behavior; its
negative control passes on the unmodified tree (adjudicated
in §5 — the plan's "both scripts MUST fail" premise is
overturned for BiDi by the capture).

Gates: `puppeteer-g2-race-bidi.mjs` 5/5, `playwright-g2-race.mjs`
5/5 (fixed tree). Negative control: CDP 2/5 — checks 1, 2, 5
fail with the verbatim "Execution context was destroyed"
message; BiDi 5/5 on the unmodified tree. Gate 2
(navigate-response ordering) green, run explicitly (§4.2).
No engine test added — the M105 tests already pin the engine
contract exactly (§3.3), and M127 changes no engine code;
battery tallies therefore match M126 exactly.
**One gate correction, M112 precedent (§5.1):** the first
full regression run was 146/1 — the M105 CDP guard
`cdp-await-promise-timeout.mjs` asserted the pre-M127
fast-error behavior (the G2 bug itself). Corrected to the
new contract (+ a 30 s bound check: never-settling promise
errors in 30,004 ms). Full regressions after correction:
**147/147, 0 failed**.

## §1. Problem + evidence

- Repro (`diag-both8.log`): sleep 0 → sync evaluate right
  after goto returns `"unset"` (works); polling a
  Promise-returning evaluate THROWS `page.evaluate:
  Execution context was destroyed, most likely because of a
  navigation.`; sleep 300 → works; sleep 1000 → works.
- The 300 ms cure is the key evidence: if the context were
  really destroyed, waiting would not fix it. The promise
  was simply still pending when the evaluate ran — a timer
  had not fired yet — and the error path, not the context,
  is broken.

## §2. Mechanism — proven by capture, not by candidate

### §2.1 CDP mechanism — PROVEN from code + the wire capture

1. **CDP evaluate used `await_wait: None`** — the "CDP
   fast-error path". `Runtime.evaluate` arm
   (`crates/veyra-devtools/src/server.rs:3533–3536`, pre-fix)
   passed `None` to `actor.evaluate`; the worker arm
   (`:3525–3530`) passed `None` to `evaluate_worker`; the
   `callFunctionOn` arms (`:3759`, `:3764`) passed `None`
   too (verified by reading the code — all four).
2. **`drive_await` (`crates/veyra-engine-api/src/lib.rs:2895`)
   with `wait: None` errors immediately** —
   `let Some(bound) = wait else { ... return Err("promise did
   not settle after draining jobs") }` (:2901–2910). No
   real-time waiting at all. With `Some(bound)` it
   sleep-slices at 5 ms, ticking all runtimes each round
   until settlement or the bound.
3. **Playwright rewrites the error.** `rewriteError`
   (playwright-core 1.65.0 `coreBundle.js`, offset 1895633)
   rewrites ANY non-JS-evaluate, non-session-closed CDP
   error into "Execution context was destroyed, most likely
   because of a navigation." — so the observed message does
   NOT prove a context was destroyed. It proves only that
   the server returned an error.
4. **The wire capture (§2.2) decides between the two live
   hypotheses** — (a) client-side throw (no `Runtime.evaluate`
   on the wire) vs (b) server fast-error. It is (b):
   Playwright DID send the evaluate, with the live context,
   and the server answered `-32602 "promise did not settle
   after draining jobs"` 5 ms later.

### §2.2 The WS-proxy capture (decisive)

Byte-verbatim WS proxy between Playwright (CDP) and
`veyra devtools` (log `~/workspace/m127-logs/ws-proxy-g2-capture.log`;
proxy scratch script `crates/veyra-devtools/tests/client/scratch-g2-ws-proxy.mjs`,
deleted after use — see §8). Timestamps are ms since the
proxy script started. The navigate + evaluate sequence:

| t | dir | frame |
|---|---|---|
| 160 | C→S | `Page.navigate id=31` (async-execution.html) |
| 199 | S→C | `Page.frameNavigated`, `DOMContentLoaded`, `domContentEventFired` |
| 209 | S→C | reply `id=31` (navigate response) |
| 210 | S→C | `Runtime.executionContextDestroyed` (id 2), then TWO `Runtime.executionContextCreated` (default + isolated utility world, both id 2), then `load` lifecycleEvent + `loadEventFired` |
| 215 | C→S | `Runtime.evaluate id=32` (utility-script bootstrap) |
| 251 | S→C | reply `id=32` → utility object `objectId 9` |
| 252 | C→S | `Runtime.callFunctionOn id=33` — `(utilityScript, ...args) => utilityScript.evaluate(...args)`, the polling Promise evaluate, `awaitPromise: true` (proven by the error text — a non-awaited call cannot produce it) |
| 257 | S→C | **ERROR `id=33`: `{"code":-32602,"message":"promise did not settle after draining jobs"}`** |

Two further facts the capture settles:

- **The context id is stable and live.** The `contextId`
  Playwright sends is per-SESSION (minted at `Session::new`
  via `NEXT_CONTEXT_ID`, server.rs:77,:1069), not per
  navigation; on navigation the server broadcasts
  `executionContextDestroyed` then `executionContextCreated`
  with the SAME id (t=210, both id 2). The Testing #3
  mechanism note ("stale context id → -32602") is WRONG on
  this point — no `-32602 "no execution context with id N"`
  appears anywhere in the capture.
- **The navigate ordering (§2.3) holds live.** The navigate
  reply (t=209) precedes `executionContextCreated` (t=210)
  and `loadEventFired` (t=210). The fix does not touch this
  path.

### §2.3 The navigate-ordering constraint — untouched

The server's navigate path deliberately sends
`executionContextCreated` ONLY AFTER the navigate response
(server.rs:1751–1761 doc comment: "never precede the
navigate response (Gate 2 asserts this)"). The fix changes
only the `await_wait` argument in the evaluate /
callFunctionOn arms — the navigate arm, the deferred-burst
(`extra`) mechanism, and the event order are untouched.
Gate 2 was run explicitly and is green (§4.2).

### §2.4 BiDi half — captured: NO FAILURE EXISTS

Per plan §2.4 the BiDi half was reproduced with a RAW BiDi
client before any design. The capture is "no error at all".

**Raw BiDi repro** (scratch script
`crates/veyra-bidi/tests/client/scratch-g2-raw-bidi.mjs`,
deleted after use; log `~/workspace/m127-logs/raw-bidi-g2-repro.log`):
raw WS to `veyra bidi`, `session.new`, subscribe to
`script`/`browsingContext` events, `getTree`, `getRealms`,
navigate to `async-execution.html`, then immediately:

- sync evaluate → `"unset"` (167 ms);
- polling Promise evaluate with the PRE-navigation realm id
  → `"sync,promise,queue,timeout"` (270 ms);
- same with `{context}` target → same value (275 ms);
- timer promise `setTimeout 200 ms` → `"timer-ok"` (478 ms).

Event stream (the key capture): all at 160 ms, right after
the navigate reply (159 ms): `navigationStarted`,
`navigationCommitted`, `domContentLoaded`, then
`script.realmDestroyed {realm: "realm-1"}`, then
`script.realmCreated {realm: "realm-1", origin:
"http://127.0.0.1:41649"}`, then `browsingContext.load`.
Veyra DOES emit `realmDestroyed` + `realmCreated` on
navigation, with the SAME realm id.

**Code facts killing the stale-realm candidate (verified
from code):** the default realm id is
`realm_id(target_id)` = `format!("realm-{target_id}")`
(dispatch.rs:500) — STABLE across navigations;
`parse_script_target` with `{realm: "realm-N"}` resolves by
parsing the tab id directly (dispatch.rs:626–633), no
registry check. `script.evaluate` resolves target via
`parse_script_target` (:571); `BIDI_AWAIT_WAIT` = 30 s at
dispatch.rs:63.

**Puppeteer/BiDi repro** (scratch script
`crates/veyra-bidi/tests/client/scratch-g2-puppeteer-bidi.mjs`,
deleted after use; log
`~/workspace/m127-logs/puppeteer-bidi-g2-repro.log`): goto,
then immediate `page.evaluate` polling Promise →
`"sync,promise,queue,timeout"`; after a 300 ms sleep → same;
fresh goto + immediate 200 ms timer promise → `"timer-ok"`.
All three resolve on the UNMODIFIED tree, exit 0.

**Where the Testing #3 "BiDi ✗" came from.** The G2 table
row (`docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`, §G) and the
"fails in all 4 driver modes" note trace to
`jscompat-diag-both7.mjs` (`diag-both7.log`): its four modes
(cdp-only / puppeteer / rawbidi / both) ALL run a Playwright
CDP `page.evaluate` on `veyra both` and vary only what BiDi
client is attached. The failing evaluate was always the CDP
one. No BiDi-driver evaluate ever failed the G2 shape. The
table's BiDi column for G2 is a misattribution, not a
second defect — recorded here so M128–M130 planning does
not chase it.

### §2.5 The sync/async asymmetry — EXPLAINED

A synchronous evaluate's value settles in the fast drain,
so it works. A still-pending Promise hits the fast-error
path and throws. 300 ms later the promise has already
resolved (its timer fired), so the fast drain settles it
and the evaluate works. The asymmetry is the fingerprint
of the `await_wait: None` path, not of a destroyed context.
Confirmed by the negative control (§4.1): check 3 (sync)
and check 4 (rejection — already settled) pass even
pre-fix; only the still-pending promises fail.

## §3. Implementation

### §3.1 The fix — `crates/veyra-devtools/src/server.rs`

One new constant + four changed arguments. No engine
change, no BiDi change, no navigate-path change.

```rust
// server.rs:93 (after the NEXT_* statics)
/// M127: the real-time bound for CDP `Runtime.evaluate` /
/// `Runtime.callFunctionOn` with `awaitPromise: true` — the
/// server waits (sleep-sliced tick pumping in `drive_await`)
/// up to this long for the promise to settle. 30 s matches
/// BiDi's `BIDI_AWAIT_WAIT` (M105) and Playwright's default
/// 30 s evaluate timeout, so the client may time out first —
/// that is the client's own timeout, not a server failure.
/// Before M127 CDP passed `None` here (the fast-error path:
/// "promise did not settle after draining jobs" with no
/// real-time waiting), which Playwright rewrote as
/// "Execution context was destroyed" for any Promise still
/// pending right after `goto` (G2). Non-awaited evaluates
/// never reach `drive_await` and are untouched.
const CDP_AWAIT_WAIT: Duration = Duration::from_secs(30);
```

- `Runtime.evaluate` worker arm (:3541) —
  `evaluate_worker(..., await_promise, None)` →
  `Some(CDP_AWAIT_WAIT)`.
- `Runtime.evaluate` page arm (:3552) —
  `evaluate(..., await_promise, None, None)` →
  `Some(CDP_AWAIT_WAIT), None` (the second `None` is the
  `sandbox`, unchanged).
- `Runtime.callFunctionOn` worker arm (:3767) —
  `call_function_on_worker(..., await_promise, None)` →
  `Some(CDP_AWAIT_WAIT)`.
- `Runtime.callFunctionOn` page arm (:3780) —
  `call_function_on(..., await_promise, None, /* sandbox */
  None)` → `Some(CDP_AWAIT_WAIT), /* sandbox */ None`.

`use std::time::Instant` → `use std::time::{Duration, Instant}`
(server.rs:30).

### §3.2 Doc update — `crates/veyra-devtools/src/actor.rs`

`EngineCommand::Evaluate` doc (:487–491) said "`None` =
the CDP fast-error path". Now: "`Some` = the wait the
driver passes — BiDi `BIDI_AWAIT_WAIT` 30 s since M105,
CDP `CDP_AWAIT_WAIT` 30 s since M127; `None` = the
fast-error contract, no real-time waiting — kept for
callers that pass `None` deliberately; no production
awaited caller does anymore."

**Callers that still pass `None` after this fix (named,
per plan §2.6):** exactly one production caller —
`addScriptToEvaluateOnNewDocument` with `runImmediately`
(server.rs:4029, `.evaluate(target_id, source, false, None,
None)`) — `await_promise` is `false`, so the wait is never
consulted (`evaluate_on_tab` calls `evaluate_js_in_realm`
for the non-awaited path). Plus the actor.rs unit tests,
all `await_promise: false`. The `None` contract itself is
unchanged; nothing awaited uses it anymore.

### §3.3 Engine test — NOT added (decided, with the seam checked)

`Engine::evaluate_js_awaited(source, wait)` is directly
callable, and the M105 test file
`crates/veyra-engine-api/tests/await_promise_wait.rs`
already pins the engine contract EXACTLY as plan §3.4
describes:

- `none_path_still_errors_fast_on_a_future_timer_promise`
  — `wait: None` → fast error "did not settle";
- `bound_waits_for_a_future_timer_promise` — `wait:
  Some(30 s)` → resolves `42`;
- `bound_settles_a_mutation_observer_promise`;
- `bound_returns_immediately_for_an_already_resolved_promise`.

M127 changes no engine code — the only code that changed
is which value the CDP server passes — so a new engine test
would re-test the same seam with the same arguments. The
driver gates (§4.1) are the proof for the server-side
change. Battery tallies must therefore match M126 exactly
(1572/1592/1572/52, cross-check 4861/47).

### §3.4 Design answers (plan §2.5)

- **Not stalling the tokio server.** Engine calls run via
  mpsc + oneshot: the CDP server's tokio tasks send the
  command and await the reply; the SLEEP happens on the
  engine thread, inside `drive_await`'s 5 ms sleep-sliced
  loop (`tick_js` each round). This is the exact shape M105
  already proved for BiDi — BiDi has passed 30 s through
  this same path since M105 with the server staying
  responsive (all BiDi suites green). The one cost is the
  same as BiDi's: a lingering awaited evaluate holds the
  single EngineActor thread until settlement or the bound,
  so other commands queue behind it — bounded at 30 s,
  and the client may time out first (below).
- **Client-side timeouts.** Playwright's own evaluate
  timeout is 30 s by default, equal to `CDP_AWAIT_WAIT` —
  for a promise that never settles, the client may time out
  first. That is the client's own timeout, acceptable and
  recorded, not "fixed". After the bound the server error
  is the same honest "promise did not settle after draining
  jobs" string. There is no CDP cancellation for in-flight
  evaluates (same as BiDi, M105): after a client-side
  timeout the server command runs to its bound.
- **Non-awaited evaluates are untouched.** `evaluate_on_tab`
  (actor.rs:3608) calls `evaluate_js_awaited_in_realm` only
  when `await_promise` is true; otherwise
  `evaluate_js_in_realm` (sync, no `drive_await`). Same
  shape in `call_function_on_tab`. Gate check 3 pins the
  sync path.
- **The navigate-ordering constraint (§2.3) is untouched.**
  No event is emitted earlier; the fix is only the wait
  bound.

## §4. Gates

### §4.1 Gate 1 — G2 race, permanent regressions (driver)

- `crates/veyra-bidi/tests/client/puppeteer-g2-race-bidi.mjs`
  (in the `puppeteer-*.mjs` glob) and
  `crates/veyra-devtools/tests/client/playwright-g2-race.mjs`
  (in the `playwright-*.mjs` glob). Local loopback fixture
  only (no live network). Both assert, on each driver:
  1. `goto` the fixture, then IMMEDIATELY (no sleep)
     evaluate a Promise resolving on a ~200 ms timer —
     resolves, does NOT throw (the G2 repro).
  2. Same, with a ~2 s timer — resolves (the wait is
     real-time, not just the fast drain).
  3. A synchronous evaluate right after goto still works.
  4. A Promise that REJECTS right after goto surfaces the
     rejection (CDP: the message contains
     `g2-reject-marker` and NOT "Execution context was
     destroyed"; BiDi: it throws and the message contains
     neither "Execution context was destroyed" nor
     "promise did not settle" — BiDi exceptionDetails
     carry no message by design, M96/N3).
  5. Fresh goto, then TWO back-to-back Promise evaluates —
     both resolve (no one-shot state left by the wait).

**Fixed tree:** BiDi **5/5**, CDP **5/5** (exit 0 both;
logs `gate-bidi-fixed.log`, `gate-cdp-fixed.log`).

**Negative control (unmodified tree — fix reverted in
source, debug rebuilt, gates re-run, fix restored,
debug + release rebuilt, gates re-run 5/5 again):**
CDP **2/5** (exit 1) — checks 1, 2, 5 FAIL with the
verbatim message `page.evaluate: Execution context was
destroyed, most likely because of a navigation.`; checks 3
(sync) and 4 (rejection — already settled) PASS even
pre-fix, which is itself the asymmetry fingerprint of
§2.5. BiDi **5/5** (exit 0) on the unmodified tree —
proving the BiDi half of G2 never existed and the BiDi
gate pins already-correct behavior. Logs
`gate-cdp-negctl.log`, `gate-bidi-negctl.log`.

### §4.2 Gate 2 — navigate-response ordering, run explicitly

The plan asked to find the gate asserting the ordering.
There is no single script named for it; the ordering is
enforced structurally by the deferred-burst (`extra`)
mechanism (server.rs:1751–1761) and asserted by the
ordering-sensitive gates:

- `cdp-early-dcl.mjs` (M44 Gate 2): **exit 0** —
  `{"ok":true,"dclAtMs":27,"navAtMs":3033,"loadFiredAtMs":3033,...}`
  — DCL 27 ms (before the navigate response at 3033 ms),
  `loadEventFired` 3033 ms (after the response). The final
  burst does not precede the response.
- `raw-navigation-committed-bidi.mjs` (M98 Gate 1):
  **exit 0** — `{"ok":true,"navigation":"loader-1",...}`.
- The WS-proxy capture (§2.2) shows the ordering live:
  navigate reply t=209, `executionContextCreated` t=210.

## §5. Risks / deviations / adjudications

1. **M105 gate `cdp-await-promise-timeout.mjs` — CORRECTED,
   M112 precedent (the gate was wrong, not the engine).**
   The first full regression run on the fixed tree was
   146/1: this gate FAILED — it asserted the pre-M127 CDP
   contract verbatim ("The M105 real-time wait is BiDi-only;
   the CDP contract from M35 ... is preserved exactly") and
   demanded that a 5 s timer promise with `awaitPromise:
   true` error FAST (< 1 s, "did not settle"). On the fixed
   tree the server waited and returned the value:
   `{"id":3,"result":{"result":{"type":"number","value":42}}}`
   — the CORRECT new behavior, the very defect M127 fixes.
   The gate was rewritten to the new contract: (1)
   callFunctionOn resolves 42 in ~5 s; (2) evaluate resolves
   1 in ~5 s; (3) already-resolved promise still returns 7;
   (4) page usable afterwards; (5) NEW — a never-settling
   promise errors "did not settle" after the ~30 s bound
   (the §5 safety property: the wait is bounded, not
   infinite). Corrected gate run: exit 0 — 42 in 5004 ms, 1
   in 5002 ms, bound error in 30,004 ms. The fast-error
   contract itself is unchanged at engine level and stays
   pinned by the M105 engine tests; the CDP server simply
   no longer passes `None` for awaited calls. Full
   regressions after the correction: **147/147**.
2. **Plan §4.1 negative control, BiDi half — OVERTURNED
   by the capture.** The plan required both gate scripts
   to fail on the unmodified tree. The BiDi script passes
   5/5 there (raw BiDi + Puppeteer/BiDi repros also pass).
   The BiDi half of G2 does not exist; the BiDi gate is a
   pin-the-passing-behavior gate. The CDP negative control
   is the real one and fails exactly as predicted (2/5,
   verbatim message). No BiDi engine/server change was
   made — there was nothing to fix.
3. **Testing #3 G2 table, BiDi column — MISATTRIBUTION,
   corrected on the record.** "BiDi ✗" and "fails in all 4
   driver modes" trace to `diag-both7`, whose four modes
   all run a Playwright CDP evaluate. The BiDi driver
   never failed the G2 shape. If the Testing side re-runs
   the G2 row, the BiDi cell should read PASS (this
   milestone's BiDi gate is the evidence).
4. **Testing #3 mechanism note — WRONG on the context id.**
   "An evaluate sent in the gap carries the stale
   (pre-navigation) context id, and `Runtime.evaluate`
   rejects a mismatched `contextId` with -32602" — the
   capture shows the context id is per-session, stable
   across navigation (SAME id 2 destroyed then re-created),
   and the evaluate was sent with the live context. The
   -32602 in the capture is "promise did not settle after
   draining jobs", not "no execution context with id N".
   The sync/async asymmetry is the fast-error path, not a
   stale id.
5. **A long server-side wait starving the actor (§5 risk).**
   Bounded by §3.4 — same as BiDi since M105, 30 s cap.
   No test showed a second command stalling behind a
   pending await (the gates issue back-to-back evaluates
   and both resolve; the full regression suite is the
   wider check).
6. **The fix masking a real context-destroyed error.**
   The error text is unchanged; only the wait changes. A
   genuinely destroyed context still errors via the
   `contextId` check (server.rs:3486–3496) — gate check 4
   and the Gate 2 run pin this. (Not directly exercised
   by a new check: no gate kills a context mid-evaluate;
   the `contextId` check is pre-existing code, unchanged.)

## §6. Wrap-up numbers

ENGINE_DECISIONS **§134**, ARCHITECTURE **§3.130**.
Regressions move 145 → **147** (the two new scripts).
Builder logs `~/workspace/m127-logs/`; parent logs
`~/workspace/m127-logs-v/`.

## §7 Parent verification

Parent-verified 2026-11-23 05:28–06:00 WIB. Verdict: **DONE —
M127 is green on every gate and every suite, with numbers
identical to the builder's on every tally.** The G2 race is
closed on the only path that ever had it (CDP). Two
adjudications were confirmed independently by the parent
(§7.1–§7.2); they are the reason this §7 is longer than
usual.

### §7.1 Adjudication 1 — the M105 gate correction is CORRECT (M112 precedent)

The builder's first full regression run was 146/1, failing
only on `cdp-await-promise-timeout.mjs` (M105). The parent
verified from the M105 eval doc itself
(`docs/AWAIT_PROMISE_WAIT_EVALUATION.md` §0 + Gate 1)
that the old guard asserted, verbatim: "`Runtime.callFunctionOn`
+ `Runtime.evaluate` with `awaitPromise: true` on a 5 s timer
promise error fast (4 ms / 2 ms, 'promise did not settle
after draining jobs')" — and that §0 declared the real-time
wait "BiDi-only" with "every CDP call site stays on the
`None` (fast-error) path with zero behavior change". That
fast error on a still-pending promise IS the G2 defect
(the same error string, the same shape). The gate pinned
the bug as the contract — the gate was wrong, not the
engine. The correction is correct in shape: it now asserts
the new contract on both methods (resolve 42 in ~5 s,
resolve 1 in ~5 s, already-resolved 7, page usable) plus
the new bound check (a never-settling promise errors "did
not settle" after ~30 s). The fast-error contract itself
is unchanged at engine level and stays pinned by the M105
engine tests (`await_promise_wait.rs`,
`none_path_still_errors_fast_on_a_future_timer_promise`).
Parent own run of the corrected gate: **exit 0, 11 OK
lines — 42 in 5004 ms, 1 in 5007 ms, bound error in
30,006 ms** (builder: 5004 / 5002 / 30,004 ms — same
shape, 2–5 ms of timing jitter). Log
`gate-cdp-timeout.log`.

### §7.2 Adjudication 2 — the BiDi half of G2 does not exist; Testing #3 misattributed it

The parent verified this from the Testing side's own
artifacts, not from the builder's word:

- `~/workspace/jscompat-logs-v/diag-both7.log` (read by the
  parent): all four modes (`cdp-only`, `puppeteer`,
  `rawbidi`, `both`) run `chromium.connectOverCDP` +
  `cdpPage.goto` + `cdpPage.evaluate` — the failing
  evaluate is a Playwright **CDP** evaluate in every mode;
  the modes vary only what BiDi client is attached. The
  script itself (`crates/veyra-bidi/tests/client/
  jscompat-diag-both7.mjs`, lines 100–117) confirms it:
  the only evaluate in the file is `cdpPage.evaluate`.
  The table row in
  `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` line 149
  marks G2 ✗/✗ (BiDi and CDP columns) — the BiDi ✗ is a
  misattribution; no BiDi-driver evaluate ever failed the
  G2 shape.
- The G2 §G mechanism note ("An evaluate sent in the gap
  carries the stale (pre-navigation) context id, and
  `Runtime.evaluate` rejects a mismatched `contextId`
  with -32602 'no execution context with id N'") is also
  wrong, and the parent verified why from the builder's
  WS-proxy log file itself
  (`~/workspace/m127-logs/ws-proxy-g2-capture.log`):
  navigate reply t=209, `executionContextDestroyed` +
  TWO `executionContextCreated` (default + isolated,
  BOTH id 2) t=210, `Runtime.callFunctionOn id=33`
  t=252, ERROR `-32602 "promise did not settle after
  draining jobs"` t=257. The context id is per-session
  and stable across navigation (same id 2 destroyed
  then re-created); the -32602 is the fast-error string,
  not "no execution context with id N" (which appears
  nowhere in the capture).
- Realm stability, from code (parent reads):
  `realm_id(target_id)` = `realm-{target_id}`
  (`crates/veyra-bidi/src/dispatch.rs:500`, comment
  verbatim: "Stable across navigations within the same
  tab"); `parse_script_target` with `{realm: "realm-N"}`
  parses the tab id directly (`dispatch.rs:626–633`), no
  registry check. The stale-realm candidate dies on both
  the capture and the code.
- Consequence for the record: the Testing #3 G2 row's
  BiDi cell should read PASS on a re-run (this
  milestone's BiDi gate is the evidence), and the G2 §G
  mechanism note is superseded by §2.1–§2.2 of this doc.
  The BiDi gate (5/5, passing on the unmodified tree
  too) is a pin-the-passing-behavior gate, and its header
  says so honestly. The plan's "both scripts MUST fail"
  negative-control premise is overturned for BiDi by the
  capture — the CDP negative control (2/5, verbatim
  "Execution context was destroyed") is the real one.

Doc nit recorded: eval §8 says the WS-proxy evaluate
"THREW t=259" while the §2.2 frame table and the log
file itself say t=257. The log is authoritative; the
2 ms is a summary-line slip, not an evidence problem.

### §7.3 Code reads (parent, own reads)

- `CDP_AWAIT_WAIT` (`crates/veyra-devtools/src/server.rs:93`):
  30 s, documented with the BiDi symmetry + the
  client-timeout note. All four arms pass it:
  `Runtime.evaluate` worker (:3541) + page (:3552),
  `Runtime.callFunctionOn` worker (:3767) + page (:3780)
  — read in context by the parent.
- The only remaining production caller passing `None` is
  `addScriptToEvaluateOnNewDocument` with `runImmediately`
  (`server.rs:4029`, `.evaluate(target_id, source, false,
  None, None)`) — `await_promise` is `false`, so the wait
  is never consulted. Verified by grepping every
  `.evaluate(` / `.evaluate_worker(` /
  `call_function_on(` / `call_function_on_worker(` call
  site in `server.rs` and `dispatch.rs`.
- `actor.rs:487–491` doc updated: `None` is now "the
  fast-error contract ... no production awaited caller
  does anymore". No engine change, no BiDi change, no
  navigate-path change — verified by reading the diff
  surface (4 changed lines + the constant + the doc).
- Gate scripts read by the parent: both new gates are the
  plan's §4.1 checks 1–5 on a loopback fixture; check 4
  is correctly split per path (CDP asserts the message
  contains the marker and NOT "Execution context was
  destroyed"; BiDi asserts on what the error is NOT,
  since BiDi exceptionDetails carry no message by design,
  M96/N3). The BiDi gate header honestly records that it
  passes on the unmodified tree.

### §7.4 Builds (parent, own runs)

- Debug + release: exit 0, exactly the 3 pre-existing
  warnings (`grep -c "^warning"` = 4 including the
  summary line). Logs `build-debug.log`,
  `build-release.log`.

### §7.5 Gates (parent, own runs, fixed tree)

- G2 BiDi `puppeteer-g2-race-bidi.mjs`: **5/5, exit 0**.
  Log `gate-bidi.log`.
- G2 CDP `playwright-g2-race.mjs`: **5/5, exit 0**.
  Log `gate-cdp.log`.
- Corrected M105 gate: **exit 0** (§7.1).
- Gate 2 ordering, run explicitly: `cdp-early-dcl.mjs`
  **exit 0** (DCL 62 ms, navigate response 3078 ms,
  `loadEventFired` 3079 ms — the burst does not precede
  the response); `raw-navigation-committed-bidi.mjs`
  **exit 0** (`{"ok":true,"navigation":"loader-1"}`).
  Logs `gate2-early-dcl.log`, `gate2-navcommitted.log`.

### §7.6 Battery (parent, own runs)

- Default: **1572 passed / 0 failed**.
- Realtext: **1592 passed / 0 failed** (no flakes this
  run — the builder's 1591/1 as-run was the known
  `microbenchmark_split_sane` flake, isolated 4/4 by
  the builder; the parent's clean run confirms the
  effective tally).
- Nodefault: **1572 passed / 0 failed**.
- Stub: **52/0**.
- True-nodefault: **73 passed / 47 failed, exit 101
  (expected)** — the failure names are byte-identical
  to M126 (47/47, no diff either way).
- Fuzz: **2000/2000 iterations, 0 panics**, slowest
  12,391 µs (#0).
- M11: **✓✓** (both hash tests 1/1).
- Cross-check: **4861/47** — exactly M126, as predicted
  (no engine test added, no delta).
- Logs `battery-{default,realtext,nodefault,stub,
  true-nodefault}.log`, `fuzz.log`,
  `battery-m11-{style,geometry}.log`,
  `battery-progress.txt`.

### §7.7 Regressions / raw / Gate 3 (parent, own runs)

- Regressions: **147/147, 0 failed** (M126 145 + the 2
  new G2 gates, both passing inside the run). Exit 0.
  Log `regressions-out.log`.
- Raw: **14/14**, exit 0. Log `raw-out.log`.
- Gate 3: **23/23**, exit 0. Log `gate3-out.log`.

### §7.8 Probes (parent, own runs)

- Modern probe, BiDi: **11/11** (`firstFailure: null` ×
  11), exit 0. Log `probe-bidi.log`.
- Modern probe, CDP: **11/11**, exit 0. Log `probe-cdp.log`.
- Old probe (example / HN / Wikipedia): **3/3 as-run**,
  exit 0. Log `probe-old.log`. Wikipedia leg: goto
  6,768 ms, innerText 109,512, textContent 146,788
  (= baseline).

### §7.9 JS-compat cross-check (parent, own runs)

- BiDi `jscompat-bidi.mjs`: **71 passed / 1 failed / 8
  deferred** (exit 1 — `ok:false` because of the one
  remaining failure). Log `jscompat-bidi.log`.
- CDP `jscompat-cdp.mjs`: **71 passed / 1 failed / 8
  deferred**, identical. Log `jscompat-cdp.log`.
- The only remaining failure on both paths is **F1
  (window.onerror)** — M128. (Parent note: the first
  BiDi run in this verification failed with
  `MODULE_NOT_FOUND` because the parent ran it from the
  devtools client dir instead of the bidi client dir —
  operator error, not an engine result; re-run from the
  correct dir gave the 71/1/8 above.)

### §7.10 Risks and follow-ups

- **A lingering awaited evaluate holds the single
  EngineActor thread until settlement or the bound**
  (eval §3.4) — the same cost BiDi has carried since
  M105, bounded at 30 s. No test showed a second command
  stalling behind a pending await (the gates issue
  back-to-back evaluates and both resolve; the full
  regression suite is the wider check). If a future
  workload shows head-of-line blocking here, it is a
  shared BiDi+CDP actor-scheduling question, not an
  M127 regression.
- **No gate kills a context mid-evaluate** (eval §5.6):
  a genuinely destroyed context still errors via the
  `contextId` check (`server.rs:3486–3496`), but no new
  check exercises it. The check is pre-existing code,
  unchanged — recorded, not a defect.
- Nothing else in this milestone needs a follow-up. The
  next milestone in the chain is M128 (window.onerror).

## §8. [LOGS — builder fills in paths + commands]

Builder logs: `~/workspace/m127-logs/` (drivers copied from
`~/workspace/m126-logs-v/`, `L=` updated to
`L=$HOME/workspace/m127-logs` in all 4, diffed — only `L=`
differs). Parent logs: `~/workspace/m127-logs-v/`.

### Builds (exit 0, 3 pre-existing warnings + summary line)

- `build-debug.log`, `build-release.log` — `cargo build
  --offline` (debug + release), re-run after the
  negative-control restore.

### Captures (BiDi half — the plan §2.4 requirement)

- `raw-bidi-g2-repro.log` — raw BiDi client, unmodified
  tree: sync `"unset"`; polling Promise with pre-nav realm
  → `"sync,promise,queue,timeout"`; `{context}` target →
  same; 200 ms timer → `"timer-ok"`. No error.
- `puppeteer-bidi-g2-repro.log` — Puppeteer/BiDi, unmodified
  tree: immediate polling evaluate, +300 ms sleep, fresh
  goto + immediate 200 ms timer — all resolve, exit 0.
- `ws-proxy-g2-capture.log` — byte-verbatim WS proxy
  (Playwright CDP ↔ `veyra devtools`), unmodified tree:
  goto done t=211, evaluate THREW t=259; frame table §2.2
  (navigate reply t=209, `executionContextCreated` t=210,
  `callFunctionOn id=33` t=252 → ERROR -32602 "promise did
  not settle after draining jobs" t=257).
- `ws-proxy-g2-debug.log` — the two proxy fixes (upstream
  WS URL must be the real `webSocketDebuggerUrl` path, not
  `/` — 404; frames must be forwarded as TEXT, not binary
  Buffers — the server drops binary frames silently).

Scratch scripts (`scratch-g2-raw-bidi.mjs`,
`scratch-g2-puppeteer-bidi.mjs`, `scratch-g2-ws-proxy.mjs`)
deleted after use, per plan.

### Gates

- `gate-bidi-fixed.log` — BiDi 5/5, exit 0 (fixed tree).
- `gate-cdp-fixed.log` — CDP 5/5, exit 0 (fixed tree).
- `gate-bidi-negctl.log` — BiDi 5/5, exit 0 (UNMODIFIED
  tree: the BiDi half never existed).
- `gate-cdp-negctl.log` — CDP 2/5, exit 1 (unmodified
  tree): checks 1, 2, 5 fail with verbatim "Execution
  context was destroyed"; checks 3, 4 pass.
- `server.rs.fixed`, `actor.rs.fixed` — the fixed sources
  backed up before the negative-control revert; restored
  afterwards (4× `Some(CDP_AWAIT_WAIT)` confirmed back),
  debug + release rebuilt, gates re-run 5/5.
- `build-debug-negctl.log` — debug build on the reverted
  tree (exit 0).
- `gate2-early-dcl.log` — M44 Gate 2 ordering: exit 0,
  DCL 27 ms, navigate response 3033 ms, loadEventFired
  3033 ms.
- `gate2-navigation-committed.log` — M98 navigationCommitted:
  exit 0, `{"ok":true,"navigation":"loader-1"}`.
- `gate-cdp-await-timeout-corrected.log` — the corrected
  M105 CDP guard: exit 0 — 42 in 5004 ms, 1 in 5002 ms,
  bound error "did not settle" in 30,004 ms.

### Battery (exit 0 overall; 21:43:59–21:54:37 UTC)

- `battery-default.log` — **1572/0** (M126 exact).
- `battery-realtext.log` — **1591/1 as-run**; the 1 failure
  is the known flake `microbenchmark_split_sane` —
  `isolated-microbench.log`: isolated re-run **4/4** →
  effective **1592/0** (M126 exact).
- `battery-nodefault.log` — **1572/0** (M126 exact).
- `battery-stub.log` — **52/0** (M126 exact).
- `battery-true-nodefault.log` — **73/47**; failure list
  diffed against M126's — byte-identical (47/47, no diff
  either way).
- `fuzz.log` — **2000/2000, 0 panics**, slowest 16,965 µs (#0).
- `battery-m11-style.log`, `battery-m11-geometry.log` —
  **M11 ✓✓**.
- Cross-check: **4861/47 effective** (4860/47 as-run, +1
  the proven realtext flake) = M126 exactly.
- `battery-progress.txt`, `battery-run.log`.

### Regressions / raw / Gate 3 / probes / JS-compat

- `regressions-run.log` — first full run: **146/1**
  (only `cdp-await-promise-timeout.mjs`, the M105 gate
  asserting the old behavior — corrected per §5.1).
- `regressions-run2.log` — after the correction:
  **147/147, 0 failed** (145 → 147 as planned).
- Per-script logs: `reg-*.log` (147 files).
- `raw-run.log` — **RAW 14/14, 0 failed**.
- `gate3-run.log` — **GATE3 23/23, 0 failed**.
- `probe-bidi.log` — modern probe BiDi **11/11**
  (`firstFailure: null` × 11), exit 0.
- `probe-cdp.log` — modern probe CDP **11/11**, exit 0.
- `probe-old.log` — old probe **3/3 as-run**, exit 0
  (Wikipedia goto 7,623 ms, innerText 109,512,
  textContent 146,788 = baseline).
- `jscompat-bidi.log`, `jscompat-cdp.log` — **71 passed /
  1 failed / 8 deferred both paths** (exit 1 — `ok:false`
  because of the one failure); the only failure is F1
  (`window.onerror`, M128); deferred 8 unchanged.
