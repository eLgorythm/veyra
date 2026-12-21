# M99 — React concurrent-render stall: diagnosis (Phase 5, modern websites)

El gassed Phase 5 continuation 2026-11-20 04:10 WIB ("lanjutkan fase 5
agar support modern website"). This milestone is the named follow-up
from M95 H1: diagnose WHY React never commits, diagnosis-first like
M89. **Zero engine changes in M99.** The fix is a follow-up
milestone once the cause is proven.

## §0. What is known (parent audit, 2026-11-20)

The M95 probe (`m95-logs-v/probe-bundle-error.mjs`, parent re-run,
output `m95-logs-v/probe-bundle-error.log`) ran the real React 19.2.5
TodoMVC bundle (`m89-logs/app.bundle.js`) over **CDP** (raw WebSocket,
`veyra devtools`, debug binary) and established:

- `BUNDLE-ERROR: null` — the bundle evaluates cleanly (M95 fixed the
  M89 TypeError). `STYLE-OK: true`, `REACT-ERRORS: []`.
- `MSG-CHANNEL: undefined` — Veyra has NO `MessageChannel` (parent
  audit: 0 matches in `crates/veyra-js/src/` + `crates/veyra-
  engine-api/src/`). React's scheduler therefore uses its
  `setTimeout(..., 0)` fallback.
- `SCHED-CALLS: ["microtask","timeout:0","microtask"]` total=3, later
  4 (one more `timeout:50`). Across ~10 s of wall-clock waiting only
  ONE `timeout:0` was ever scheduled by React.
- `FIBER: {rootTag:3, lanes:32, childLanes:0, child:null}` — pending
  work, never a child fiber. `ROOT-HTML-LEN: 0` after 5 s + 5 s.
- A plain page `setTimeout(50)` DOES fire (`MY-TIMER-LATER: fired`).
- Dispatching `DOMContentLoaded` by hand does NOT unstick it
  (M80's missing dispatch is eliminated as the cause).
- Manual `appendChild` + `MutationObserver` DO work — the commit
  phase's DOM APIs exist.
- `MINIMAL-RENDER: no-global-react` — the webpack bundle exposes no
  `window.React`, so the minimal-render split could not run.
- `PERF-NOW: 9158.502432000001:0` — two `performance.now()` reads in
  one evaluate return the SAME value (delta 0).

Parent audit of the timer/clock machinery (all verified in code):

- CDP pumps timers on idle: `crates/veyra-devtools/src/actor.rs:1624`
  `TICK_INTERVAL = 10 ms`, `:1651` `recv_timeout`, `:2536`
  `engine.tick_js(Instant::now())` — "No command arrived within
  TICK_INTERVAL: fire due JS timers (M32)".
- **BiDi NEVER pumps timers**: zero matches for `TICK_INTERVAL`,
  `tick_js`, or `tick(` in `crates/veyra-bidi/src/` (5 files). The
  engine's navigate/evaluate paths do not tick internally either
  (`tick_js` is called in production only from the CDP actor loop).
- `performance.now()` reads `state.now - time_origin`
  (`crates/veyra-js/src/bindings.rs:4992-5009`, comment: "never from
  the wall clock per call"). `state.now` is set ONLY in `tick()`
  (`crates/veyra-js/src/runtime.rs:2413`). The clock is therefore
  FROZEN between ticks — it advances in ~10 ms steps on CDP and never
  advances after load on BiDi.
- `tick()` fires ALL due timers in one call (snapshot, sorted by due
  time); timers created during a tick fire on a LATER tick
  (`runtime.rs:2412`).

## §1. Goal and success criterion

Identify the MECHANISM of the stall with evidence that discriminates
between the hypotheses in §2. Success = a written root cause that
explains ALL of the §0 readings (one scheduled `timeout:0`, lanes:32
pending, child:null, zero errors, plain timers firing, DCL dispatch
not helping) + a named fix with its scope (which files, what the fix
must change) OR the elimination of every hypothesis with the
experiment that killed it. A root cause that explains only some of
the readings is not done.

## §2. Hypotheses (test in this order)

- **H-A — the scheduled slice never fires.** React's one `timeout:0`
  callback never executes (despite plain timers firing), so
  `performWorkUntilDeadline` never runs and `isMessageLoopRunning`
  stays true forever, blocking any reschedule. Discriminator: wrap
  the scheduled callback to log FIRING (not just scheduling) with
  `performance.now()` at fire time. If it never fires while a plain
  timer scheduled at the same time does fire, H-A is proven and the
  difference between the two timers is the next question.
- **H-B — the slice fires but the work loop bails immediately.**
  `performWorkUntilDeadline` runs, `flushWork` enters
  `workLoopConcurrent`, and `shouldYieldToHost()` is true on the
  first unit, so the loop exits with `hasMoreWork` false and nothing
  reschedules. Discriminator: same firing log + a probe of
  `performance.now()` before/inside the callback. Note the frozen
  clock cuts BOTH ways here — reason from the actual numbers, do not
  assume: a frozen clock makes `currentTime >= deadline` FALSE
  (deadline = startTime + 5 ms, startTime = frozen now), which
  predicts NO yield; if the loop still bails, find what else makes
  it bail (read React 19's minified scheduler/work-loop against
  Veyra's semantics).
- **H-C — the slice fires, the loop runs, but the commit never
  lands.** The render completes (or throws) and the commit phase
  hits a missing API. Discriminator: fiber walk after the firing +
  `__reactErrors` (the probe wrapper already records callback
  throws driver-visibly). A throw with an empty `__reactErrors`
  kills H-C; a throw naming a missing API proves it.
- **H-D — the clock.** React's deadline math depends on
  `performance.now()` advancing DURING the slice. Discriminator:
  log `performance.now()` at slice start, inside the work loop (via
  a wrapped `queueMicrotask`/`setTimeout` chain), and at slice end.
  If the clock is frozen for the whole slice AND the loop needs it
  to advance (e.g. `shouldYieldToHost` is consulted across an
  `await` boundary), H-D is the mechanism. Do not confuse H-D with
  H-B: H-B is "bails at once", H-D is "needs a moving clock".
- **H-E — BiDi-only starvation (separate bug, same milestone).**
  Run the SAME probe over BiDi: if BiDi shows zero scheduler
  progress (no firing at all) while CDP shows one firing, the BiDi
  server's missing tick loop is a proven second bug — record it as
  a named fix (add the M32 10 ms idle tick to the BiDi server loop),
  even though it is NOT the CDP stall's cause (the stall reproduces
  on CDP, where ticks happen).

## §3. Experiments (minimum set)

- **E1 — reproduce on the current tree.** Copy
  `m95-logs-v/probe-bundle-error.mjs` into `m99-logs/` (parent logs
  `m99-logs-v/`), re-run as-is on the debug binary over CDP.
  Must reproduce the §0 readings (lanes:32, child:null, 0 errors)
  before any other experiment counts.
- **E2 — firing log.** Extend the probe's `setTimeout` wrapper to
  record when each scheduled callback actually EXECUTES (time +
  `performance.now()` at fire), not just when it is scheduled.
  Settles H-A vs H-B/H-C.
- **E3 — pump-count.** After the bundle loads, issue N explicit
  `Runtime.evaluate` calls (each is a pump opportunity on CDP) and
  log FIBER + ROOT-HTML-LEN after each. If the mount lands after K
  pumps, the stall is chain starvation and K is the number that
  matters. If it never lands after 100 pumps, the slice itself is
  stuck (H-B/H-C/H-D).
- **E4 — minimal global-React render.** Fetch a UMD/global React
  19.2.5 + ReactDOM build into `m99-logs/` (vendored for the probe
  only, never into the repo) and render `<div>hello-mini</div>` via
  `window.ReactDOMClient.createRoot`. Splits "React-in-Veyra
  broken" from "TodoMVC-app-specific". If the minimal render also
  stalls, the gap is in React's scheduler path; if it mounts, the
  gap is app-specific (router/suspense/a specific API the app
  uses) — then bisect the app's bundle the same way.
- **E5 — BiDi comparison.** Run E1's probe over BiDi (Puppeteer or
  raw WS) and compare scheduler progress with CDP. Settles H-E.
- **E6 — scheduler read.** Read React 19's minified
  scheduler/work-loop (from `m89-logs/app.bundle.js`, find the
  scheduler chunk by the `MessageChannel` / `setTimeout` fallback
  strings) against Veyra's job/timer semantics and write down, for
  each scheduler vehicle React can use (`MessageChannel`,
  `setTimeout`, `queueMicrotask`, `performance.now`,
  `navigator.scheduling`), whether Veyra provides it and with what
  semantics. This is the evidence base for H-B/H-D, not a
  substitute for E2–E4.

## §4. Gates

- **Gate 1 — diagnosis.** E1 reproduces the stall; E2–E5 run with
  logs saved in `m99-logs/`; the eval doc names the root cause
  (§1 criterion) or eliminates every hypothesis with the killing
  experiment. No engine change of any kind.
- **Gate 2 — no-change proof.** Battery on the untouched tree must
  match M98 EXACTLY: 1427/1447/1427/52, TND 73/47, fuzz 2000/2000,
  M11 ✓✓, cross-check 4426/47. Any delta is a red flag (the tree
  must be untouched — verify with `grep` that no `.rs` file changed
  vs the M98 tree).
- **Gate 3 — regressions unchanged.** Regressions 95/96 (only the
  known Wikipedia flake, proof as usual), raw 9/9, Gate 3 23/23,
  probes 11/11 both drivers.

## §5. Non-goals

- No engine fix in M99 — not `MessageChannel`, not a BiDi tick
  loop, not a clock change. Those are M100 candidates once M99
  proves which one is the cause.
- No changes to gate scripts, the regression suite, or any doc
  except the M99 eval doc.
- Do not "fix" the probe by weakening it (e.g. longer waits that
  hide the stall, or a different bundle that mounts for unrelated
  reasons). A mount that appears must be explained, not celebrated.

## §6. Deliverables

- Eval doc `docs/REACT_STALL_EVALUATION.md` §§0–6 (builder):
  §0 evidence, §1 method, §2 hypothesis results (one subsection
  per hypothesis, verdict + killing experiment), §3 the named fix
  (files + scope) or the elimination record, §4 gates, §5 open
  items, §6 log index. Parent writes §7.
- Logs in `~/workspace/m99-logs/` (builder) and
  `~/workspace/m99-logs-v/` (parent verification). Probe scripts
  live in the log dirs, never in a test glob. The UMD React build
  (if fetched) lives in `m99-logs/` only.
