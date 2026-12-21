# BiDi `awaitPromise` waits in real time — Evaluation (M105)

## §0. What shipped

M105 closes the M103 §7.4 gap: over BiDi, Puppeteer's
`waitForSelector` on a not-yet-present node failed for ALL
selectors, because `await_promise_value` did 10 rounds of
`drain_jobs()` + `tick(Instant::now())` with NO real-time
wait — a 500 ms timer never became due, so it errored
"promise did not settle after draining jobs" and the
WaitTask terminated. M105 adds a bounded, sleep-sliced
real-time wait to the await path, **BiDi-only**: both BiDi
entry points pass a 30 s bound; every CDP call site stays
on the `None` (fast-error) path with zero behavior change.

The change is small and threaded, not a new mechanism
(`tick(now)` already advances the virtual clock — the loop
just has to sleep between pumps):

- `BoaRuntime::await_promise_value` gains a bound parameter
  (`Option<Duration>`): `None` = today's behavior (10 fast
  rounds, fast error); `Some(d)` = after the 10 rounds,
  sleep 5 ms slices, re-reading `Instant::now()` each slice
  and pumping `drain_jobs` + `tick` until the promise
  settles or the deadline. Same error string after the
  bound ("promise did not settle after draining jobs").
- The bound threads through `eval_awaited` /
  `call_function_on` (runtime + `JsRuntime` trait), the
  engine (`evaluate_js_awaited` / `call_function_on`), and
  the devtools actor (`EngineCommand::Evaluate` /
  `CallFunctionOn` gain `await_wait`).
- BiDi `script.evaluate` and `script.callFunction` pass
  `await_promise.then_some(BIDI_AWAIT_WAIT)` (30 s, matches
  Puppeteer's default `waitForSelector` timeout). CDP
  `Runtime.evaluate` / `Runtime.callFunctionOn` pass `None`.

**Gate-found finding (NOT an M105 bug — pre-existing BiDi
realm gap, out of scope, see §4):** `waitForSelector`
after ANY navigation fails with "Could not find object
with given id". Proven during this milestone with a raw-WS
probe and temporary Puppeteer instrumentation (reverted
afterward, diff-clean): Puppeteer runs WaitTasks in its
isolated realm (sandbox `__puppeteer_internal_*`, id never
set — Veyra has one realm per context and never emits a
sandboxed `realmCreated`), so the isolated realm's cached
`puppeteerUtil` handle is never refreshed on navigation
and dies with the old realm (a pre-navigation root handle
is dead after a reload, proven raw). The main realm DOES
get the destroy+create pair and refreshes fine. The gate
therefore runs all waits on ONE page load (four late nodes
at 500/1500/2500/3500 ms) instead of reloading between
polling variants. The isolated-realm lifecycle is a
separate milestone's work.

**Test-timing finding (virtual clock, M99):** the
engine's timer clock (`state.now`) only moves on `tick`,
so it can lag real time by the whole `navigate` (tens of
ms on a loaded VM, >100 ms in the real-text battery).
Two consequences, both handled in the tests, NOT by
weakening the engine:
- A 100 ms timer can fire after ~25 ms of REAL time (the
  bound-path engine test asserts the VIRTUAL-clock delta
  via `performance.now()` instead: ~100 ms, proving the
  wait loop pumped `tick` forward).
- A 100 ms timer can be ALREADY DUE at the first fast-round
  tick (staleness > 100 ms), so the `None`-path engine test
  uses a 5 s timer (far beyond any plausible navigate lag)
  — its first 100 ms version failed exactly this way in the
  first real-text battery run, and the 5 s version is green
  in both configs. The gate windows are deliberately wide
  (250 ms–15 s) for the same reason: #late resolved in
  362 ms, #late2 in 1009 ms for 500/1500 ms timers.

## §1. Code map

- `crates/veyra-js/src/runtime.rs`
  - `await_promise_value` (:1709): 10 fast rounds as before,
    then the sleep-sliced loop under `Some(d)` (5 ms
    slices, `Instant::now()` re-read per slice, promise
    state checked after every slice).
  - `eval_awaited` (:1627), `call_function_on` (:1768),
    `call_function_on_inner` (:1789): `wait: Option<Duration>`
    parameter, threaded to `await_promise_value`.
  - `JsRuntime` trait (:451, :469) + stub impl (:3443,
    :3453): same parameter (stubs ignore it).
  - Test callers patched with `None`: `mutation_observer.rs`
    ×2, `indexed_db.rs`, `fetch_companions.rs`,
    `stub_runtime_errors.rs` ×2.
- `crates/veyra-engine-api/src/lib.rs`
  - `evaluate_js_awaited` / `call_function_on` (:2284):
    `wait: Option<Duration>`, threaded to the runtime.
  - Test callers patched with `None`: `layout.rs`,
    `contexts.rs` ×2, `element_style.rs`, `exceptions.rs`
    ×2, `bidi_locate_nodes.rs` ×7, `xpath.rs`.
- `crates/veyra-devtools/src/actor.rs`
  - `EngineCommand::Evaluate` / `CallFunctionOn` (:419,
    :438) gain `await_wait: Option<Duration>`; `Actor::evaluate`
    / `Actor::call_function_on` (:1052, :1064), handler
    (:1905, :1969), `evaluate_on_tab` (:3027) /
    `call_function_on_tab` (:3114) thread it to the engine.
  - CDP call sites pass `None`: `server.rs:3350`
    (`Runtime.evaluate`), `:3528` (`callFunctionOn`),
    `:3753` (evaluate, await=false); actor.rs tests pass
    `None` (5 sites).
- `crates/veyra-bidi/src/dispatch.rs`
  - `BIDI_AWAIT_WAIT: Duration = 30 s` (:61, with doc
    comment); `script.evaluate` (:2035) and
    `script.callFunction` (:2172) pass
    `await_promise.then_some(BIDI_AWAIT_WAIT)`.
- New engine tests: `crates/veyra-engine-api/tests/
  await_promise_wait.rs` (157 lines, `#![cfg(feature =
  "network")]`, tests `#[cfg(feature = "js")]`, TestServer
  `/ok` page):
  1. bound waits for a 100 ms timer promise via
     `call_function_on` (value 42, virtual-clock delta
     ~100 ms, real elapsed < 2 s);
  2. `None` path errors fast on a 5 s timer promise
     ("did not settle", < 1 s);
  3. bound settles a MutationObserver-resolved promise
     (node added after 50 ms);
  4. bound returns immediately for an already-resolved
     promise (< 500 ms) + runtime still usable.
- New Gate 1 scripts (see §2).

`cargo check --offline --all-targets`: clean, 0 errors
(warnings pre-existing — verified: `intersection.rs:472`
unused `super::*`, `form.rs:952` unused `state`,
`exceptions.rs:12` unused `CallArgument` import,
`dispatch.rs:7099` `mut session`,
`fetch_companions.rs:37` unused `eval_num`).

## §2. Gates

### Gate 1 — BiDi main + CDP guard — green

- BiDi `crates/veyra-bidi/tests/client/
  puppeteer-wait-for-selector-bidi.mjs` (247 lines):
  **exit 0, 16/16 OK**
  (`~/workspace/m105-logs/gate1-bidi-wait-for-selector.log`):
  existing `#early` fast (108 ms); `#late` mutation
  polling resolves (362 ms); `#late2` via
  `::-p-xpath` resolves (1009 ms); `#late3` interval
  polling resolves (1048 ms); `#late4` rAF polling
  resolves (941 ms); `#never` rejects `TimeoutError` at
  2002 ms (client timeout); subsequent `page.evaluate(() => 1)`
  returns 1 after 28,026 ms (the timed-out server command
  runs to its 30 s bound — no BiDi cancellation — then the
  actor is free again); interval counter `__ticks` = 324
  (timers kept firing through the 30 s wait).
- CDP `crates/veyra-devtools/tests/client/
  cdp-await-promise-timeout.mjs` (208 lines, raw WebSocket
  — `newCDPSession` needs unimplemented
  `Target.attachToBrowserTarget`): **exit 0, 10/10 OK**
  (`~/workspace/m105-logs/gate1-cdp-await-promise-timeout.log`):
  `Runtime.callFunctionOn` + `Runtime.evaluate` with
  `awaitPromise: true` on a 5 s timer promise error fast
  (4 ms / 2 ms, "promise did not settle after draining
  jobs"); already-resolved promise still returns 7; page
  usable afterwards. NOTE: `callFunctionOn` surfaces the
  host error as a transport error (-32602), while
  `Runtime.evaluate` surfaces the same message as
  `exceptionDetails` — pre-existing server behavior, not
  an M105 difference; the guard asserts on the message
  either way.
- Engine tests `await_promise_wait.rs`: **4/4** in the
  default config and **4/4** under `--features real-text`
  (workspace-level run).

### Gate 2 — battery + fuzz + M11 — green

Drivers copied from `m104-logs-v/`, `L=` updated in EVERY
driver first, diffed (differ by exactly the `L=` line).
Second (final) run after the test-2 timer fix (§0):

- default **1467/0** (M104: 1463, +4 = the new engine tests)
- realtext **1487/0** (M104: 1483, +4)
- nodefault **1467/0** (M104: 1463, +4)
- stub **52/0**
- true-nodefault **73/47** — name-set diff vs M104 EMPTY
  (same 47 pre-existing js-dependent failures)
- cross-check **4546** (= 4534 + 12 = +3×4, exact)
- fuzz **2000/2000, 0 panics** (slowest 13,081 µs)
- M11 style + geometry hash tests pass (hashes unchanged)

First battery run caught the test-2 100 ms timer failure
in realtext (1 failed, 1486 passed) — fixed by the 5 s
timer (§0), full battery re-run clean. Logs:
`~/workspace/m105-logs/battery-{default,realtext,nodefault,stub,true-nodefault}.log`,
`fuzz.log`, `battery-m11-{style,geometry}.log`.

### Gate 3 — regressions + raw + gate3 + probes — green

- Regressions **113/113** (111 + 2 new scripts; no
  Wikipedia flake this run)
  (`~/workspace/m105-logs/regressions-summary.log`).
  New scripts inside the run: CDP guard 10 OK-lines,
  BiDi gate 16 OK-lines
  (`reg-cdp-await-promise-timeout.mjs.log`,
  `reg-bidi-puppeteer-wait-for-selector-bidi.mjs.log`).
- Raw **9/9** (`~/workspace/m105-logs/raw-summary.log`).
- Gate 3 **23/23** (`~/workspace/m105-logs/gate3-summary.log`).
- Probes (from the regression logs): modern **11/11 CDP**
  + **11/11 BiDi** (every site `firstFailure: null`),
  old probe **3/3**.

## §3. The Puppeteer WaitTask mechanism (verified from sources)

Puppeteer 25.18.1 (`puppeteer-core/lib/puppeteer/`):

- `bidi/Realm.js:153` — `Realm.#evaluate` ALWAYS passes
  `awaitPromise: true` to `script.callFunction`.
- `common/WaitTask.js` — `waitForSelector` builds a
  `WaitTask` (default `mutation` polling); `rerun()`
  creates the poller via `evaluateHandle`, calls
  `poller.start()` (fire-and-forget), then awaits
  `poller.evaluateHandle(poller => poller.result())` —
  the Deferred promise, resolving only when a mutation
  makes the selector match.
- `injected/Poller.js` — `MutationPoller.start()` runs
  `fn()` once, then observes with `MutationObserver`;
  `IntervalPoller` uses `setInterval`; `RAFPoller` uses
  `requestAnimationFrame`. All three resolve the same
  Deferred shape, so all three need the server to wait.
- The server wait works because `tick(now)` sets
  `state.now = now` and fires timers with `due <= now` —
  a sleeping loop advances the virtual clock. The actor
  thread is blocked during the wait (inherent; nothing
  else runs on it during a command anyway). Interval
  timers fire on schedule during a long wait (gate step
  8: `__ticks` = 324 after ~34 s).

## §4. Deviations from the plan

1. **Engine test 1 assertion (§3.1):** the plan says
   "elapsed < 2 s and ≥ 80 ms" in REAL time. The real-time
   floor is wrong for this engine — the virtual clock can
   lag real time by the navigate, so a 100 ms timer fired
   after 24.7 ms real (first run). The test asserts the
   VIRTUAL-clock delta (`performance.now()` before/after:
   ≥ 80 ms, < 2000 ms) + real elapsed < 2 s instead.
   The real-time upper bound still proves "not
   bound-limited"; the virtual delta proves the wait loop
   pumped `tick` forward instead of returning instantly.
2. **Engine test 2 timer (§3.1):** the plan's 100 ms timer
   is wrong in the other direction — on a loaded VM the
   clock lag exceeded 100 ms, so the timer was already due
   at the first fast-round tick and the `None` path
   returned 42 instead of erroring (first battery realtext
   run). Changed to a 5 s timer (far beyond any plausible
   navigate lag). The behavior under test is unchanged.
3. **Gate 1 BiDi polling variants (§3.2):** the plan's
   "fresh late node" steps assumed reloads between
   variants. Reloads are impossible for `waitForSelector`
   in the current BiDi realm model (§0, isolated-realm
   gap — pre-existing, out of scope). The gate uses one
   load with four late nodes (#late/#late2/#late3/#late4
   at 500/1500/2500/3500 ms) instead. Same coverage
   (mutation, xpath, interval, rAF), no reloads.
4. **`Runtime.evaluate` error shape (CDP guard):** the
   plan says both CDP methods error fast with the message.
   `callFunctionOn` returns a transport error; `evaluate`
   returns `exceptionDetails` with the same message
   (pre-existing). The guard asserts the message either
   way.
5. **Gate timing windows:** the plan's "≈500 ms" is
   ~362 ms in practice (stale virtual clock, §0). Windows
   are 250 ms–15 s — they prove real waiting without
   pinning the millisecond.

## §5. Open items / follow-ups (NOT this milestone)

- **BiDi isolated-realm lifecycle (gate-found, §0):**
  `waitForSelector` (and any `puppeteerUtil`-dependent
  call) after a navigation fails — Puppeteer's isolated
  realm (sandbox `__puppeteer_internal_*`) never gets a
  `realmCreated` with its sandbox, so its cached util
  handle dies with the old realm. Needs `script.createRealm`
  / sandboxed `realmCreated` support (or equivalent) as
  its own milestone. Affects every Puppeteer BiDi flow
  that navigates then waits — NOT just this gate.
- **No BiDi cancellation** (plan §4): after a client-side
  timeout the server command runs to its 30 s bound
  (gate step 7: 28,026 ms). Named limitation.
- **30 s bound vs longer client timeouts** (plan §4): a
  `waitForSelector` with a client timeout > 30 s for a
  node appearing after 30 s still fails server-side.
- Inline `onclick` wiring — M106, El gassed, after M105
  wraps. Do NOT touch here.
- `evaluateOnNewDocument` / `addPreloadScript` `contexts`
  (M96 §2.8) — still open.

## §6. Log index

All logs in `~/workspace/m105-logs/`:

- `gate1-bidi-wait-for-selector.log` — BiDi Gate 1, 16 OK
- `gate1-cdp-await-promise-timeout.log` — CDP guard, 10 OK
- `battery-default.log` (1467/0), `battery-realtext.log`
  (1487/0), `battery-nodefault.log` (1467/0),
  `battery-stub.log` (52/0),
  `battery-true-nodefault.log` (73/47),
  `battery-m11-style.log`, `battery-m11-geometry.log`,
  `fuzz.log` (2000/2000), `battery-progress.txt`
- `regressions-summary.log` (113/113) + `reg-*.log` /
  `reg-bidi-*.log` per script
- `raw-summary.log` (9/9), `gate3-summary.log` (23/23)
- Probe tallies from `reg-playwright-modern-probe.mjs.log`
  (11/11 CDP), `reg-bidi-puppeteer-modern-probe-bidi.mjs.log`
  (11/11 BiDi), `reg-playwright-probe.mjs.log` (3/3 old)

## §7. Parent verification (parent only)

Verdict: **DONE, GREEN.** Parent re-ran everything on the
final tree from its own logs directory (`~/workspace/
m105-logs-v/`, all four drivers copied from `m104-logs-v/`
and differing by exactly the `L=` line) with the builder's
numbers reproduced exactly, plus two parent probes that
bound the headline (§7.3). No plan errors found; the
builder's five deviations (§4) are all accepted — the test-1
virtual-clock assertion and the test-2 5 s timer are the
honest fix for the M99 stale-clock fact, not weakenings.

### §7.1 Code read (parent)

- `runtime.rs: await_promise_value` — the `None` path is
  byte-identical in behavior to M104 (10 fast rounds, same
  error string); the `Some(d)` path sleeps 5 ms slices,
  re-reads `Instant::now()` per slice, checks the promise
  state after every slice, and returns the SAME error string
  after the bound. The doc comment above it was updated to
  describe the M105 behavior.
- Threading verified end to end: `eval_awaited` /
  `call_function_on` (runtime + `JsRuntime` trait + stubs) →
  engine `evaluate_js_awaited` / `call_function_on` →
  devtools actor `EngineCommand::Evaluate` / `CallFunctionOn`
  (`await_wait`). CDP call sites pass `None` (`server.rs:
  3350`, `:3528`); BiDi passes
  `await_promise.then_some(BIDI_AWAIT_WAIT)` at both entry
  points (`dispatch.rs:2035` evaluate, `:2172`
  callFunction); `BIDI_AWAIT_WAIT = 30 s` (`:61`, doc comment
  records the no-cancellation caveat).
- `await_promise_wait.rs` read in full: the virtual-clock
  note is correct (a 100 ms timer CAN fire after ~25 ms real
  when the navigate left `state.now` stale), the virtual
  delta ≥ 80 ms proves the loop pumped `tick` forward, and
  the 5 s timer in test 2 is far beyond any plausible
  navigate lag. The MutationObserver test is the WaitTask
  shape at engine level.

### §7.2 Tallies (parent, own runs)

- Gate 1 BiDi `puppeteer-wait-for-selector-bidi.mjs`:
  **exit 0, 16/16 OK** — `#early` fast, `#late` mutation,
  `#late2` xpath, `#late3` interval, `#late4` rAF, `#never`
  `TimeoutError` at 2004 ms, server responsive after
  28,010 ms, `__ticks` = 323 (builder: 324 — same shape, a
  different count of 100 ms ticks across the 30 s wait).
- Gate 1 CDP `cdp-await-promise-timeout.mjs`: **exit 0,
  10/10 OK** — fast errors in 4 ms / 2 ms, resolved promise
  still returns 7.
- Engine tests `await_promise_wait.rs`: **4/4**.
- Battery: default **1467/0**, realtext **1487/0**,
  nodefault **1467/0**, stub **52/0**, TND **73/47** with the
  name-set diff vs M104 EMPTY (47 = 47, identical sets),
  fuzz **2000/2000, 0 panics** (slowest 13,178 µs parent /
  13,081 µs builder), M11 style + geometry hash tests pass
  (hashes unchanged), cross-check **4546** (= 4534 + 12,
  exact). New engine tests: 4 net. Suite 111 → 113.
- Regressions **113/113** (exit 0, `REGRESSIONS: pass=113
  fail=0`), raw **9/9**, Gate 3 **23/23**.
- Probes: BiDi modern **11/11** (`firstFailure: null` ×11);
  old probe **3/3**; CDP modern **10/11 as-run** — the one
  failure is nextjs.org with the KNOWN transient
  (`unsupported content type: text/markdown`, listed in the
  standing flakes), so the parent re-ran the probe
  standalone: **exit 0, 11/11 `firstFailure: null`** — flake
  confirmed, effectively 11/11.

### §7.3 Parent probes — the headline has a bound

The builder's gate-found isolated-realm finding (§0) is
real and parent-verified with two own probes
(`~/workspace/m105-logs-v/parent-*-probe.mjs`, deleted from
the client dirs after the run):

- BiDi: goto → `waitForSelector('#late')` **PASSES** in
  487 ms (the M105 fix, first load). Goto again →
  `waitForSelector('#late')` **FAILS in 5 ms** ("Waiting for
  selector `#late` failed", cause "Waiting failed") — the
  WaitTask dies instantly on the stale isolated-realm
  handle, exactly as the builder diagnosed (Puppeteer's
  `__puppeteer_internal_*` realm never gets a sandboxed
  `realmCreated` after a navigation). Plain `page.evaluate`
  after the second navigation still works ("early") — the
  main realm refreshes fine, so this is BiDi-realm-only.
- CDP/Playwright: the same two-goto shape **PASSES both
  times** (1428 ms / 1306 ms) — Playwright polls via repeated
  `evaluate` in the main realm, so it never touches the
  isolated realm.

So M105 closes the M103 gap for the first load after
connect — the standard goto-then-wait flow works — but any
script that navigates a SECOND time and then waits still
fails over BiDi. That is a pre-existing realm-lifecycle gap,
NOT an M105 bug, and it needs its own milestone
(`script.createRealm` / sandboxed `realmCreated`). It is
recorded here and in §5 so the next milestone's gate doesn't
mistake it for a wait failure.

### §7.4 Accepted deviations (parent)

All five §4 deviations accepted as written. Two notes of
my own: (1) the 28 s post-timeout evaluate in the BiDi gate
is the honest cost of no BiDi cancellation — the actor is
blocked for the full 30 s bound after a client timeout, and
any future long-wait design must reckon with that; (2) the
gate's "one load, four late nodes" shape is forced by the
§7.3 realm gap, not a coverage shortcut — mutation, xpath,
interval, and rAF polling are all genuinely exercised.

