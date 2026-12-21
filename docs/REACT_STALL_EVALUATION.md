# M99 — React concurrent-render stall: diagnosis (Phase 5, modern websites)

Diagnosis only, like M89. **Zero engine changes.** The fix is a
follow-up milestone (M100 candidate) once the cause is proven — and
it is proven here.

## §0. Evidence

### §0.1 The stall, reproduced on the current tree (E1)

`m99-logs/e1-reproduce.log` — copy of the M95 probe, debug binary,
CDP. All §0 readings of `docs/M99_PLAN.md` reproduce exactly:

- `BUNDLE-ERROR: null`, `STYLE-OK: true`, `MSG-CHANNEL: undefined`,
  `REACT-ERRORS: []`.
- `SCHED-CALLS: ["microtask","timeout:0","microtask"]` total=3,
  later 4 (`timeout:50` — the probe's own timer, not React's).
- `FIBER: {rootTag:3, lanes:32, childLanes:0, child:null}`,
  `ROOT-HTML-LEN: 0` after 5 s + 5 s.
- `MY-TIMER-LATER: fired` — plain timers work.
- `PERF-NOW: 9066.54...:0` — delta 0 within one evaluate.
- DCL dispatch does not unstick; manual `appendChild` +
  `MutationObserver` work.

### §0.2 The slice fires (E2) — `m99-logs/e2-firing.log`

- `FIRED: ["microtask#1@perf=0", "timeout:0#2@perf=2138.75",
  "microtask#3@perf=2138.75"]`, later `timeout:50#4@perf=7264.34`
  (the probe's own timer).
- After the firing: no new scheduler calls, no errors, fiber
  unchanged (lanes:32, hasChild:false).
- `PERF-NOW-LATER: 14097.36` — the clock advances across ticks in
  ~10 ms steps; frozen within a tick.

### §0.3 Pump-count (E3) — `m99-logs/e3-pump.log`

100 rapid back-to-back `Runtime.evaluate` calls delivered **zero
ticks**: `PERF-NOW-END: 0`, fired stayed 1, sched stayed 2, mount
never landed. Rapid evaluates are NOT pump opportunities — the CDP
idle tick needs a ≥10 ms gap in the driver command stream. E3 as
designed is inconclusive (no ticks delivered); E2 already covers
"many real ticks, still stalled".

### §0.4 Minimal global-React render mounts (E4) — `m99-logs/e4-mini.log`

React 18.3.1 UMD (React 19 ships NO UMD build — unpkg 404, so
18.3.1 used): `MINI-HTML: <div>hello-mini</div>`,
`MINI-ERROR: null`, mounted in 200 ms, one `timeout:0#1` fired at
perf=1425.87. **The scheduler path works; the stall is
app-specific, not "React-in-Veyra broken".** Deviations: Veyra has
no `self` (probe shimmed `window.self = window` + fetch+eval, the
proven M95 path); `<script src>` onload/onerror never fired
(`m99-logs/e4-mini-diag.log`, `MARKS: []`) — open item, scripts
still execute. Caveat: post-mount fiber read showed lanes:16,
hasChild:false despite DOM present — fiber reads are secondary
evidence (possibly stale/alternate fiber); DOM is primary.

### §0.5 BiDi comparison (E5) — `m99-logs/e5-bidi.log`

Puppeteer 25.18.1 over `veyra bidi`: **identical to CDP** — same
sched/fired/fiber, clock advanced to 14130, timers fired. Side
artifact: `MY-TIMER` evaluate threw `Protocol error
(script.evaluate): invalid argument promise did not settle after
draining jobs` (BiDi awaitPromise drain; the timer itself fired).

### §0.6 BiDi clock probe (E5b) — `m99-logs/e5b-bidi-clock.log`

**Plan §0 premise OVERTURNED: BiDi DOES pump timers.** On BiDi,
after 1 s driver idle `performance.now()` went 0 → 1026.4 and a
plain `setTimeout(50)` fired; after a 2nd idle second → 2039.8.
Mechanism verified in code: the 10 ms idle tick lives in the
SHARED `EngineActor` thread (`crates/veyra-devtools/src/actor.rs:1624`
`TICK_INTERVAL`, `:1651` `recv_timeout`, `:2536` `tick_js`), which
the BiDi server reuses verbatim (`crates/veyra-bidi/src/server.rs:96,:168`
`EngineActor::start`). The parent's "zero matches in veyra-bidi/src"
was true but the conclusion was wrong — the tick is in neither
server, it is in the shared engine thread. **There is no BiDi
tick-loop fix to name.** Related code facts: `tick_js` is called in
production only from actor.rs:2536 (+ bench); `await_promise_value`
(runtime.rs:1679, M35) also pumps `tick` up to 10 rounds while
awaiting a promise, but only when the completion value IS a promise
(`eval_awaited`); the BiDi server loop has no timer branch (only
WS/shutdown select + the M60 live-event pump, which pumps broadcast
events, not timers).

### §0.7 Scheduler read (E6) — React 19.2.5, module 477 in `m89-logs/app.bundle.js`

Minified scheduler + reconciler decoded (names mapped in the
working notes; the mapping below is what the eval relies on):

- `E` (schedulePerformWorkUntilDeadline) prefers **setImmediate**,
  then **MessageChannel**, else **setTimeout(...,0)**. Veyra:
  setImmediate presumably absent (verify), MessageChannel absent
  (proven), setTimeout works via idle tick.
- `T()` (shouldYieldToHost) = `!!y || !(now - P < 5)`. `y` is set
  true ONLY by `requestPaint` (`ie()`), called only from `vc()`
  (commit layout phase) — never before a commit. **`isInputPending`:
  0 matches in bundle; `navigator.scheduling`: 0 matches** — React
  19.2.5's scheduler does NOT use them. So shouldYield is a pure
  5 ms deadline; with Veyra's frozen clock (`now - P` stays ~0
  during a slice, single-threaded, tick cannot run mid-slice) **the
  work loop can NEVER yield by time on Veyra**.
- `sc()` (workLoopConcurrent) = `for(;null!==hs &&!oe();) cc(hs)` —
  runs to completion or throw.
- `N()` (performWorkUntilDeadline): reschedules via `E()` iff tasks
  remain after the loop; if the queue empties, `x=false`, no
  reschedule; schedules `R(S, delay)` for the next delayed task.
- `Cf` uses native `queueMicrotask` (Veyra has it; microtasks drain
  after evaluate). `Ac` enqueues a root in the sync queue + microtask
  flush. microtask#1 = sync flush; microtask#3 scheduled during the
  slice.
- `ensureRootIsScheduled` (~134507): lanes 1–2 = sync (microtask
  path); lane 32 → NormalPriority via scheduler. `Fe(n)`: 2/8 →
  UserBlocking, 32/default → Normal, 268435456 → Idle. Timeouts:
  Immediate −1, UserBlocking 250, Normal 5000, Low 10000, Idle
  1073741823.
- `Ic` (performConcurrentWorkOnRoot): bails if commit in progress;
  `wc()` flush; `Pe` = getNextLanes — if 0, return null (no
  continuation); else render (`Ys`), re-schedule (`jc`), and return
  `Ic.bind` continuation ONLY if `callbackNode` is unchanged.
- `Pe` (getNextLanes): returns 0 if `pendingLanes==0` OR all pending
  lanes are suspended and not pinged and not warmable.
- `nc` (throw handler, ~122754): thenable → ys=6; sentinels Xa/Za →
  3, Ja → 4, Ri → 8; else ys=1 (real error).
- `dc` (throwException, ~124166): thenable → attach ping via `xc` +
  unwind to nearest Suspense boundary (tag 13/31) or Offscreen (22).
- `xc` (attachPingListener, ~132114): `t.then(e, e)` — SAME function
  for both args (the ping signature).
- `tl(e)` = `status` fulfilled/rejected check; `nl` = `use()` hook
  read (suspends on pending thenable via `t.then(Rt,Rt)`).
- `Ys` (renderRootConcurrent, ~118020): concurrent fn with switch on
  `ys` (cases 1,2,9,3,4,7,5,6,8); case 2/9 = suspension: if `tl(l)`
  unwind (`fc`), else `l.then(t,t)` ping + break out (returns 0 =
  in progress if `hs` non-null). Exit statuses: 0 in progress,
  1 fatal, 2 errored, 3 suspended, 4 suspended w/ delay,
  5 completed, 6 did not complete (`pc()`: `0===Es&&(Es=5)` on
  completion; `mc()`: `Es=6` on incomplete).
- Lane constants (React 19): 1 Sync, 2 InputContinuousHydration,
  4 InputContinuous, 8 DefaultHydration, 16 Default,
  32 TransitionHydration, 64+ transitions. Fiber `lanes:32` =
  pending lane 32.

### §0.8 Suspension-ping probe (E7) — `m99-logs/e7-suspend.log`

`THEN-SAME-FN: []` — no same-function `.then` call was ever recorded
(no ping via `xc` or `l.then(t,t)`, no `use()` suspension). Only 4
`.then` calls total, all `same:false`, 3 settled, 1 unsettled (id 3,
origin unknown). **CREATED: all 3 divs at perf=0**
(`div@sched0@perf=0` ×2 + `div@sched2@perf=0`) — the one
post-scheduling div was created during bundle eval / the sync-flush
microtask (perf 0), NOT during the slice. The render never reached
the complete phase for even one host component in the slice. Stall
reproduced identically (lanes:32, child:null, 0 errors, same
sched/fired).

### §0.9 Console capture (E8) — `m99-logs/e8-console.log`

**THE BREAKTHROUGH.** Wrapping `console.error`/`console.warn`/
`window.onerror`/`unhandledrejection` before the bundle runs
caught what the M95 probe could not see — React DOES log the
failure, via `onRecoverableError` → `console.error`, and nothing
else:

```
CONSOLE-ERRORS: ["    at <main> (eval at :2:191403)\n
    at get location (eval at :2:193130)\n
    at ht (eval at :2:225386)\n
    at eo (eval at :2:52459)\n
    at Wi (eval at :2:72951)\n
    at ou (eval at :2:83206)\n
    at cc (eval at :2:123748)\n
    at uc (eval at :2:123676)\n
    at ic (eval at :2:123518)\n
    at Ys (eval at :2:119262)\n
    at Ic (eval at :2:134814)\n
    at N (eval at :2:187555)\n
    at <main> (script:0:1:426)\n"]
CONSOLE-WARNS: []
WINDOW-ERRORS: []
```

The stack (innermost first) reads: the throw at bundle line 2
col 191403 → `get location` (the history object's `location`
getter) → `ht` (the Router component) → `eo`/`Wi` (render function
component) → `ou` (beginWork) → `cc` (performUnitOfWork) → `uc`
(workLoopSync) → `ic` (synchronous render entry, try/catch around
the work loop with `nc` = handleThrow) → `Ys`
(renderRootConcurrent) → `Ic` (performConcurrentWorkOnRoot) → `N`
(scheduler slice, `performWorkUntilDeadline`) → the `setTimeout`
callback wrapper (`script:0:1:426`). The error's message line is
empty in Boa's stack format (see §0.10 for the message, reproduced
exactly); the stack alone already names the site. One console.error
only, logged once — React dedupes the recoverable error. All other
§0 readings identical to E1 (lanes:32, child:null, ROOT-HTML-LEN 0,
sched/fired 3→4).

Note: the first E8 run failed before the page script ran
(`TIMEOUT waiting for bundle eval`, everything `undefined`) — a
probe bug, not an engine result: the console wrapper declared
`var _ce` which collided with the probe's existing
`const _ce = document.createElement.bind(document)` (`Identifier
'_ce' has already been declared`, whole inline script refused to
parse). Renamed to `_cerr`/`_cwarn`, re-ran clean.

### §0.10 The throw site, decoded — bundle `m89-logs/app.bundle.js` line 2

The three innermost frames resolve to **React Router's
`createHashHistory`** (`@remix-run/router`, vendored in the bundle):

```js
// col 191403 — the throw (inside getLocation):
function o(e={}){            // createHashHistory(options)
  return p(
    function(e,t){           // getLocation(window, history)
      let {pathname:n="/", search:r="", hash:a=""}
        = d(e.location.hash.substring(1));   // <-- THROWS HERE
      ...
    },
    function(e,t){ ... },    // createHref
    function(e,t){ ... },    // validator
    e)}
// col 193130 — the getter that calls it:
function p(e,t,n,a={}){      // createHistory(...)
  let {window: o = document.defaultView, v5Compat: i = !1} = a,
      u = o.history, ...;
  let v = {
    get action(){ return f },
    get location(){ return e(o, u) },   // <-- e = getLocation
    ...
  };
}
// col 225386 — the caller (Router component, `ht`):
let l = t.useRef();
null == l.current && (l.current = o({window:a, v5Compat:!0}));
let i = l.current,
    [u,s] = t.useState({action:i.action, location:i.location}),
    //                                     ^^^^^^^^^^^^ reads the getter
```

So during the Router component's **initial render**, React calls
`useState({action, location})` whose initializer reads
`history.location`, which calls `getLocation(window, history)`,
which reads `window.location.hash.substring(1)`.

### §0.11 The missing API, proven live (E9/E9b) — `m99-logs/e9-location.log`, `m99-logs/e9b-location-parts.log`

- `typeof window.location`: `object` — it exists. `window.location.href`:
  `http://127.0.0.1:36145/` — correct.
- **`window.location.hash`: `undefined`.** `window.location.pathname`,
  `.search`, `.protocol`, `.host`, `.hostname`, `.port`, `.origin`:
  all `undefined` (E9b `LOCATION-PARTS` JSON shows only `href`).
- `document.location`: `undefined`.
- `HASH-READ: THREW: TypeError: cannot convert 'null' or 'undefined'
  to object` — evaluating `window.location.hash.substring(1)`
  reproduces the router's exact throw (Boa's TypeError message for
  a method call on `undefined`).
- `new URL(window.location.href).hash/pathname/search` DO work
  (E9b `URL-PARTS`) — the URL parser already computes every part;
  only the `Location` object lacks the accessors.
- Code: `build_location` (`crates/veyra-js/src/bindings.rs:4635`)
  builds the Location object with **only the `href` accessor**.
  `VeyraUrl` drops fragments at parse time (bindings.rs:4034
  comment; `URL.prototype.hash` is hardcoded `""`, "documented, not
  faked"), and `document_url` loses the fragment (E9b: navigated to
  `/some/path?x=1#frag`, `href` came back without `#frag`).
  `pushState`/`replaceState` DO keep fragments in the entry URL
  (`resolve_history_url`, bindings.rs:4826-4874) — the fragment
  survives in history entries, but not in `document_url`.

## §1. Method

Diagnosis only; zero engine changes (verified: no `.rs` file newer
than `docs/M99_PLAN.md`, §4). Experiments in plan order E1–E6,
then the follow-ups the evidence demanded: E7 (suspension-ping
discriminator, after E6 mapped the ping signature `t.then(e, e)`),
E8 (console capture, after E7 left "render throws silently" as the
only untested shape), E9/E9b (Location surface, after E8 named the
exact expression). Each hypothesis was killed or confirmed by its
own experiment, not by fitting — E5b overturned the plan's §0
premise (BiDi DOES pump timers) and is recorded as such.

## §2. Hypothesis results

### H-A — the scheduled slice never fires. ELIMINATED (E2)

The slice FIRES: `timeout:0#2@perf=2138.75` and `microtask#3`
fired in the same tick, and the E8 console.error stack proves the
slice ran the render (frames `N → Ic → Ys → ic → uc → cc → ou →
Wi → eo → ht → get location → throw`). Plain timers firing was
never the discriminator — the scheduled callback fires too.

### H-B — the slice fires but the work loop bails immediately. ELIMINATED (E6 + E8)

By code reading: `shouldYieldToHost` is a pure 5 ms deadline
(`T() = !!y || !(now - P < 5)`); `y` (needs-paint) is set only by
`requestPaint`, called only from the commit layout phase — never
before a commit. With Veyra's frozen clock, `now - P` stays ~0
during a slice, so the deadline condition is FALSE: the loop
cannot yield by time on Veyra. And by observation: the slice did
NOT bail — it entered the sync work loop (`uc`), ran `beginWork`
(`ou`) on the Router, and threw inside the render. A bail would
leave no throw and no console.error.

### H-C — the slice fires, the loop runs, but the commit never lands. CONFIRMED (E8 + E9/E9b)

The render **throws a real TypeError on a missing Web API**, and
React catches it internally. The plan's discriminator was "a throw
naming a missing API proves it" — E8's console.error stack names
the site (`window.location.hash.substring(1)` inside React
Router's hash history), and E9 reproduces the identical TypeError
from that exact expression. The throw is caught by the render
entry's try/catch (`ic`, `catch(t){nc(e,t)}` — handleThrow), so it
never reaches the timer callback, never reaches `__reactErrors`,
never reaches the driver, and never reaches M96's
`script_errors()` surfacing (which covers uncaught script
exceptions, not errors React catches and reports via
`console.error`). React's error recovery then runs and ends with
the root unmounted/empty and no continuation scheduled — which is
why the queue empties, `isMessageLoopRunning` goes false, and
nothing ever reschedules. (The precise error-recovery lane dance
inside `Ys` case 2 is read from bundle code and consistent with
the observed end state; it is not separately probe-proven, and it
does not matter for the fix: any re-render would throw again on
the same missing accessor.)

### H-D — the clock. ELIMINATED (E2 + E6 + E5b)

The clock IS frozen within a slice (E2: perf delta 0 within one
evaluate) and advances only across ticks (E5b: 0 → 1026.4 →
2039.8) — but the stall does not need a moving clock. H-B's
reading shows a frozen clock makes shouldYield FALSE (no yield),
i.e. it predicts the loop runs to completion, which is what
happened (it ran to the throw). The loop never consults the clock
across an `await` boundary here; no `await` exists in this path.
The frozen clock is a real Veyra quirk, but it is not the
mechanism of THIS stall.

### H-E — BiDi-only starvation. ELIMINATED as the stall's cause (E5 + E5b)

Same probe over BiDi: identical stall (same sched/fired/fiber).
And the plan's premise was wrong: BiDi DOES pump timers — the
10 ms idle tick lives in the shared `EngineActor` thread, reused
verbatim by the BiDi server (`server.rs:96,:168`). There is no
BiDi tick-loop fix to name, and no separate BiDi bug was found by
this comparison. (The `MY-TIMER` evaluate throwing `promise did
not settle after draining jobs` on BiDi is a side artifact of the
awaitPromise drain, not a stall cause — the timer fired.)

## §3. The named fix (M100 candidate — NOT built in M99)

**Root cause:** `window.location` exposes only `href`. React
Router's hash history reads `window.location.hash.substring(1)`
during the Router's initial render; `hash` is `undefined`, so the
read throws `TypeError: cannot convert 'null' or 'undefined' to
object`; React catches it internally, logs one recoverable error
to `console.error`, recovers to an empty root, and never
reschedules. That single missing accessor explains ALL §0
readings: one scheduled `timeout:0` (the slice ran once, threw,
queue emptied, no reschedule), lanes:32 pending (the failed
update's lanes never commit), child:null (no commit ever ran),
zero driver-visible errors (the throw never escapes React's
try/catch), plain timers firing (timers are fine), DCL dispatch
not helping (not a lifecycle issue), manual appendChild working
(the commit phase's DOM APIs exist — the render never gets there).

**Scope:**

1. `crates/veyra-js/src/bindings.rs`, `build_location` (~:4635):
   add getters for `hash`, `pathname`, `search`, `protocol`,
   `host`, `hostname`, `port`, `origin`, derived from
   `state.document_url` via the existing URL parser (`parse_url` /
   the `URL` class's accessors — E9b proves the parser already
   computes every part). `document.location` (currently
   `undefined`) should alias `window.location` in the same change.
2. **Fragment plumbing (must be proven in M100, not assumed):**
   `VeyraUrl` drops fragments at parse time and `document_url`
   loses the fragment (E9b), while `pushState`/`replaceState`
   keep fragments in history entries. A `hash` getter returning
   `""` unblocks the initial render (the router then defaults to
   `/`), but correct routing on `#/active` loads and on hash
   changes needs the fragment to survive navigation and
   `pushState`/`replaceState` into `document_url` (or a per-tab
   fragment slot the getter reads). M100 must prove the fragment
   survives a hash navigation with a probe, not just implement
   the getter.
3. **Gate for M100:** re-run the E1 probe — the bundle must mount
   (`ROOT-HTML-LEN > 0`, lanes clear, `H1: 1`); plus a
   hash-navigation case (load with `#/active` → the active filter
   renders) and the existing location/history tests. The minimal
   React 18 render (E4) already mounts, so it is not a gate.
4. **Explicitly NOT the fix:** `MessageChannel`, a BiDi tick
   loop, or a clock change. None is implicated by any experiment.
   (MessageChannel remains a real gap — React just does not need
   it here, it uses the setTimeout fallback.)

## §4. Gates

- **Gate 1 — diagnosis.** E1 reproduces the stall; E2–E9b run with
  logs in `m99-logs/`; root cause named in §3 against the §1
  criterion (explains all §0 readings). No engine change of any
  kind. **PASS.**
- **Gate 2 — no-change proof.** Battery on the untouched tree must
  match M98 EXACTLY: 1427/1447/1427/52, TND 73/47, fuzz 2000/2000,
  M11 ✓✓, cross-check 4426/47. No `.rs` file newer than
  `docs/M99_PLAN.md` (verified before the battery run; empty
  result). **PASS — exact match.** default 1427/0, realtext
  1447/0, nodefault 1427/0, stub 52/0, true-nodefault 73 passed /
  47 failed (the known no-default-features failures — JS disabled
  in that build, same 47 as M98), fuzz 2000/2000 0 panics, M11
  style ✓ (`1 passed`) + geometry ✓ (`1 passed`), cross-check
  4426/47. Phase exits match M98's final run exactly
  (true-nodefault 101, all others 0).
- **Gate 3 — regressions unchanged.** **PASS — 96/96** (better
  than the expected 95/96: the known Wikipedia flake did NOT fail
  the script this run — in `reg-playwright-probe.mjs.log` the
  Wikipedia goto SUCCEEDED in 8545 ms and the body loaded
  (textContentLength 146726); only the screenshot step hit the 10 s
  timeout, and the script still exited 0; in M98 the same flake
  failed the goto step and the script). Raw **9/9**, Gate 3
  **23/23**, probes **11/11 null both drivers** (modern-probe
  `firstFailure:null` ×11 CDP + ×11 BiDi, identical to M98).

## §5. Open items

- M100 candidate: the §3 fix (Location surface + fragment
  plumbing). Not built here.
- `document.location` is `undefined` (E9b) — same fix as §3.1.
- `URL.prototype.hash` is hardcoded `""` (M8, documented) —
  subsumed by the fragment-plumbing question in §3.2.
- `window.self` is missing (E4 finding) — separate gap, unrelated
  to the stall.
- `<script src>` onload/onerror never fire (E4-diag finding) —
  separate gap, unrelated to the stall (scripts execute).
- `console.error` from React's `onRecoverableError` is invisible
  to the driver except by wrapping `console` in the page (M96's
  `script_errors()` covers uncaught exceptions, not console
  output) — the E8 technique (wrap console before the bundle)
  is now the proven way to see framework-internal errors.
- `setImmediate` presumably absent (E6) — unverified, unrelated
  to the stall (React falls back to setTimeout).
- Carried from the prior record (not re-verified here): BiDi
  `script.callFunction` object/array args (M86),
  `URL.createObjectURL` (excluded from M83), WebSocket
  binary-frame delivery, no JS DOMContentLoaded/load events
  dispatched to the page (M80), `navigationFailed`/
  `navigationAborted` events (M98 non-goal), E007 Numpad Enter
  conflation, console diff idle-tick hole (M96), insert bucket
  ~2.4 ms (M92 §6), plus iframes, shadow DOM, XPath, bfcache, etc.

## §6. Log index (`~/workspace/m99-logs/`)

- Drivers (copied from `m98-logs-v/`, `L=` updated to `m99-logs`
  in all four, diff-verified to differ only in `L=`):
  `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
  `run-gate3.sh`.
- `e1-reproduce.log` — E1 stall reproduction (CDP).
  Probe: `probe-bundle-error.mjs` (copy of M95's).
- `e2-firing.log` — E2 firing log. Probe: `probe-firing.mjs`
  (builder `build-probe-firing.py`).
- `e3-pump.log` — E3 pump-count (100 evaluates, 0 ticks).
  Probe: `probe-pump.mjs` (builder `build-probe-pump.py`).
- `e4-mini.log`, `e4-mini-diag.log` — E4 minimal React 18.3.1
  render mounts. Probes: `probe-mini.mjs`,
  `probe-mini-diag.mjs` (builder `build-probe-mini2.py`);
  vendored UMD builds `react-18.3.1.production.min.js`,
  `react-dom-18.3.1.production.min.js` (probe-only, never in
  the repo).
- `e5-bidi.log` — E5 BiDi comparison (Puppeteer 25.18.1).
  Probe: `probe-bidi.mjs` (builder `build-probe-bidi.py`).
- `e5b-bidi-clock.log` — E5b BiDi clock probe (BiDi DOES pump
  timers). Probe: `probe-bidi-clock.mjs`.
- `e7-suspend.log` — E7 suspension-ping probe (no same-fn
  `.then`). Probe: `probe-suspend.mjs` (builder
  `build-probe-suspend.py`).
- `e8-console.log` — E8 console capture (the breakthrough:
  `CONSOLE-ERRORS` stack). Probe: `probe-console.mjs`
  (builder `build-probe-console.py`).
- `e9-location.log` — E9 `window.location.hash` is `undefined`;
  `hash.substring(1)` throws the identical TypeError.
  Probe: `probe-location.mjs`.
- `e9b-location-parts.log` — E9b full Location surface (only
  `href` exists) + fragment dropped from `document_url`.
  Probe: `probe-location2.mjs`.
- Gate logs (Gate 2/3, all complete): `battery-*.log`, `fuzz.log`,
  `battery-progress.txt`, `battery-stdout.log`,
  `regressions-stdout.log` (96/96), `reg-*.log`,
  `raw-stdout.log` (9/9), `reg-raw-*.log`,
  `gate3-stdout.log` (23/23), `gate3-*.log`.

## §7. Parent verification

### 7.1 What the parent checked independently

- **Code read — the missing API.** `build_location`
  (`crates/veyra-js/src/bindings.rs:4635`) builds the Location
  object with exactly ONE accessor, `href` (getter-only, reads
  `state.document_url`). No `hash`, `pathname`, `search`,
  `protocol`, `host`, `hostname`, `port`, or `origin` exists
  anywhere in the function. The root cause's code half is confirmed
  by reading, not by trusting the builder.
- **Own live probe — the throw.** The parent wrote its own probe
  (`m99-logs-v/parent-location-verify.mjs`, log
  `m99-logs-v/parent-e9-verify.log`, CDP, debug binary, fixture URL
  with path + query + `#frag`): `HREF` comes back WITHOUT the
  fragment (`http://127.0.0.1:42595/some/path?x=1` — the fragment
  is dropped from `document_url`, corroborating §3.2);
  `window.location.hash` / `pathname` / `search` / `origin` are
  all `undefined`; `document.location` is `undefined`; and the
  router's exact expression `window.location.hash.substring(1)`
  throws `TypeError`. The builder's E9 is reproduced by an
  independent script.
- **Log reads.** `e8-console.log`: the slice fires
  (`timeout:0#2@perf=2106.8`) and the single `CONSOLE-ERRORS`
  entry carries the stack (`get location` at :2:193130, throw at
  :2:191403, frames `N → Ic → Ys → ic → uc → cc → ou → Wi → eo →
  ht → get location`). `e4-mini.log`: minimal React 18.3.1 mounts
  in 200 ms (`MINI-HTML: <div>hello-mini</div>`).
  `e5b-bidi-clock.log`: BiDi clock 0 → 1026.4 → 2039.8 across
  idle seconds, timers fired.
- **Gates tallied from the builder's saved logs.**
  Battery: default 1427/0, real-text 1447/0, no-default 1427/0,
  stub 52/0, true-nodefault 73/47, fuzz 2000/2000 (slowest
  12,643 µs), M11 ✓✓ — an EXACT match with M98, as a
  no-change milestone must show. Regressions 96/96 (the
  Wikipedia flake did not fail the script this run — goto
  8,545 ms, body 146,726 chars; only its screenshot step
  timed out, script exit 0), raw 9/9, Gate 3 23/23, probes
  11/11 null both drivers. No `.rs` file is newer than
  `docs/M99_PLAN.md` (`find` empty) — the tree is untouched.
- **Hypothesis verdicts accepted.** H-A eliminated by E2's firing
  log (the slice fires); H-B eliminated by E6's scheduler read
  (shouldYield is a pure 5 ms deadline, frozen clock makes it
  false) plus E8 (the loop ran into the render and threw);
  H-C confirmed by E8+E9; H-D eliminated (the frozen clock
  predicts no yield, which is what happened — the loop ran to
  the throw); H-E eliminated by E5+E5b. The elimination chain is
  complete and each link has its own experiment.

### 7.2 Correction on the record — the parent's plan §0 premise was wrong

The plan's §0 stated "BiDi NEVER pumps timers" (zero matches in
`crates/veyra-bidi/src/`). That premise is OVERTURNED by E5b, and
the parent accepts the correction: the 10 ms idle tick lives in
the SHARED `EngineActor` thread (`crates/veyra-devtools/src/
actor.rs:1624` `TICK_INTERVAL`, `:1651` `recv_timeout`, `:2536`
`tick_js`), which the BiDi server reuses verbatim
(`crates/veyra-bidi/src/server.rs:96` — "The engine-thread actor
(M21, reused verbatim)", `:168` `EngineActor::start`). The
parent verified both sites in code. The "zero matches" grep was
true; the conclusion drawn from it was wrong, because the tick
is in neither server — it is in the shared engine thread. There
is no BiDi tick-loop fix to name, and the M99 kickoff message to
El (which repeated the wrong premise) is corrected here and in
the report. The audit lesson is recorded: when two servers share
an actor, grep the actor, not the servers.

### 7.3 Verdict: M99 DONE (diagnosis)

The root cause is proven to the plan's §1 criterion: it explains
every §0 reading (one scheduled `timeout:0`, lanes:32 pending,
child:null, zero driver-visible errors, plain timers firing, DCL
dispatch not helping, manual append working). The named fix is
scoped in §3: Location getters (`hash`/`pathname`/`search`/
`protocol`/`host`/`hostname`/`port`/`origin` + `document.location`
alias) derived from `document_url` via the existing URL parser,
PLUS fragment plumbing proven by probe (a bare `hash` getter
returning `""` unblocks the first render but mis-routes `#/active`
loads). Explicitly not the fix: `MessageChannel`, a BiDi tick
loop, or a clock change — no experiment implicates any of them.

### 7.4 Caveats (minor, do not block the verdict)

- E4 used React 18.3.1, not 19, because React 19 ships no UMD
  build (unpkg 404, recorded in §0.4). The split it provides —
  "the scheduler path works, the stall is app-specific" — rests
  on the shared setTimeout-fallback mechanism, and the decisive
  proof (E8+E9) runs on the real 19.2.5 bundle anyway.
- E3 as designed was inconclusive (100 rapid evaluates deliver
  zero ticks — the CDP idle tick needs a ≥10 ms gap in the
  command stream). Recorded as such; E2 already covers "many
  real ticks, still stalled", so nothing depends on E3.
- The precise error-recovery lane dance inside `Ys` (case 2) is
  read from bundle code and consistent with the end state, not
  separately probe-proven. It does not matter for the fix: any
  re-render would throw again on the same missing accessor.

### 7.5 Open items / next

- **M100 candidate (needs El's Gas):** the §3 fix — Location
  surface + fragment plumbing, gated by the E1 probe mounting
  (`ROOT-HTML-LEN > 0`, lanes clear, `H1: 1`) plus a
  hash-navigation case (`#/active` renders the active filter).
- New gaps found by M99 (not the stall's cause, recorded):
  `window.self` missing, `<script src>` onload/onerror never
  firing (scripts still execute), `setImmediate` presumably
  absent (unverified), `console.error` from frameworks invisible
  to the driver except by wrapping `console` in the page (the E8
  technique is now the proven way to see framework-internal
  errors).
- The React stall investigation (M95 H1) is CLOSED by this
  milestone. Phase 5's next step is M100, not another diagnosis.
