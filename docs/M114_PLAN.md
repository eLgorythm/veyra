# M114 PLAN — Timer-clock staleness (refresh `now` at engine entry points)

## §0. Goal

Close the M111 §2.7 named follow-up: a 50 ms `setTimeout` can
resolve in 2–7 ms after a blocking command. The clock
(`HostState.now`) only advances when `tick()` runs, and a
blocking command starves ticks (the engine is synchronous), so
a timer created after the block gets `due = stale_now + 50 ms`
— already in the past in wall time — and fires at the next
tick, 2–3 ms later. After M114, a timer created after a
blocking command resolves in ~its delay, measured in wall
time, in BOTH the main realm and sandboxes.

## §1. Audit facts (parent-verified, 2026-11-21)

### §1.1 Clock plumbing

- `HostState.now: Instant` (runtime.rs:1238), set at creation
  (1334) and ONLY in `BoaRuntime::tick(now)` (2957–2958).
- Timer creation: `due = borrowed.now + delay`
  (bindings.rs:5357). `performance.now()` reads `state.now`
  (bindings.rs:5447) — frozen between ticks.
- `tick_js(now)` (lib.rs:2528) ticks ALL runtimes (main +
  sandboxes, ascending tab-id) then `after_js_for`. The actor
  loop drives it: `rx.recv_timeout(TICK_INTERVAL)`
  (actor.rs:1717) → `engine.tick_js(Instant::now())` (2617);
  also lib.rs:2668. That is the ~10 ms idle tick. A command
  being processed blocks `recv_timeout`, so no tick runs
  during it.
- Proven symptom (M111 §2.7): 3 ms after a 45 ms blocking
  command; the main realm does the same (diagnostic: main-1
  at 27 ms, sandbox-after-idle at 2 ms).

### §1.2 Why the M111 fix was reverted — the constraint

A refresh-`now`-at-every-JS-entry-point fix was implemented,
verified (all six diagnostic probes 52–79 ms), then REVERTED:
it breaks the driven-clock contract pinned by three tests:
- `timers_interval_repeats_and_clear_cancels`
  (runtime.rs:4365, unit test — drives `tick(t0+100/200/300)`
  manually)
- `timers_zero_interval_does_not_spin` (runtime.rs:4378)
- `performance_now_increases_and_time_origin_stable`
  (raf_rect.rs:167)

The tests assume `HostState.now` moves ONLY when `tick()` is
called with an explicit `Instant`. An `eval()` that refreshes
`now` to wall-clock makes the manual `tick(t0+...)` anchors
miss (e.g. `due = wall_now + 100` > `t0 + 100` → tick fires 0
instead of 1). The `timers_timeout_fires_once` anchor comment
(runtime.rs:4343) shows the same fragility: creation alone
can take >50 ms under parallel load.

**The constraint is therefore: do NOT refresh inside runtime
`eval` (or any other `BoaRuntime` JS entry point the unit
tests exercise directly). The three tests must keep passing
UNCHANGED.**

## §2. Design

### §2.1 Refresh at the ENGINE layer, at command start

The server symptom lives at the engine layer, not the runtime
layer: refresh `now` when a command STARTS, in the engine
entry points (lib.rs — the shared path for BiDi + CDP), so
`due` is computed from fresh wall time. The unit tests call
`runtime.eval` directly and never go through the engine entry
— they never see the refresh, so the driven-clock contract is
preserved exactly.

- New primitive: `BoaRuntime::refresh_now()` (runtime.rs, next
  to `tick`): sets `state.now = Instant::now()`, fires NO
  timers, drains NOTHING. The minimal shape — a clock set,
  not a tick.
- The refresh covers ALL runtimes of the tab (main + every
  sandbox runtime) at command start — the same set `tick_js`
  covers. A `setTimeout` created in ANY realm after the
  refresh gets a fresh `due`.
- The builder MUST audit the actual call graph first and
  record it in the eval §2: enumerate the engine entry points
  (BiDi dispatch.rs → engine methods, CDP dispatch, engine
  input, navigation) and refresh at the shared choke point if
  one exists, else at each entry point. Do NOT refresh inside
  `tick()` itself (it already sets `now` from its argument)
  and do NOT refresh inside `BoaRuntime::eval` / `callFunction`
  / `dispatch_*` (the reverted fix — the unit tests would
  break).

### §2.2 What changes, what does not

- `performance.now()` in the server path now advances by wall
  time between commands (it jumps forward by the blocking
  command's duration between two evaluates). That is CORRECT
  per spec (wall-clock-based) and matches the M111 diagnostic
  probes (52–79 ms). The driven-clock contract is a
  TEST-HARNESS contract for the raw runtime, not a server
  contract — the eval must say so explicitly.
- Intervals rescheduled at tick use the tick's `now` —
  unaffected. Overdue timers fire at the next tick — correct
  (they ARE overdue). No timer fires early and none is lost:
  the refresh only moves `now` forward to wall time; a timer
  whose `due` is in the future stays in the future.
- `await_promise_value`'s wait loop (M105, pumps `tick`) is
  already covered — the builder verifies (not assumes) that
  its path does not double-refresh or skip the refresh, and
  records the finding.

### §2.3 Out of scope (named, not authorized)

- Any change to the `tick()` / `tick_js()` driving (idle
  interval, `recv_timeout` shape) — the refresh is additive.
- `setImmediate`, `requestAnimationFrame` clocking (separate
  concerns; `raf_rect` pins `performance.now` across ticks
  and must stay green).
- The remaining chain items (run_scripts order, first-use
  tax, session-scoped preload, module identity, onload
  unification, worker realms, sync delivery, combined
  CDP+BiDi server).

## §3. Semantics (what the gates prove)

- After M114, in the server path: run a blocking command
  (~45 ms busy loop), then create a 50 ms timer and wait for
  it — it resolves in ~50 ms of wall time (gate: `awaitMs >=
  40`, allowing jitter; the M111 gate logged 2–3 ms for the
  same scenario). The main realm AND a sandbox realm both
  show this (the staleness hits both).
- `performance.now()` read after a blocking command is ~the
  wall time since the previous read (it jumps by the block
  duration), not frozen at the pre-block tick.
- The three driven-clock unit tests pass UNCHANGED (no
  re-anchoring, no expectation change).
- A timer created WITHOUT a preceding block is unaffected
  (its `due` was already fresh).

## §4. Gates

### §4.1 Gate 1 — BiDi (new script)

New `crates/veyra-bidi/tests/client/puppeteer-timer-clock-bidi.mjs`
(Puppeteer drives the page; raw-WS BiDi client for the
sandbox; local HTTP fixture). Assertions (5):
1. (main) After a ~45 ms blocking evaluate in the MAIN realm,
   a 50 ms `setTimeout` awaited via `awaitPromise` resolves
   with `awaitMs >= 40`.
2. (sandbox) Same scenario in a sandbox realm (`iso`):
   `awaitMs >= 40`.
3. (perf) `performance.now()` after the blocking command is
   greater than before it by at least ~40 ms (wall time
   advanced, not frozen).
4. (control-no-block) A 50 ms timer awaited WITHOUT a
   preceding block resolves with `awaitMs >= 40` (proves the
   fix did not break the normal path — and that the pre-fix
   measurement was specific to the blocking case).
5. (iso) The sandbox sees no main globals.
Log: `~/workspace/m114-logs/gate1-bidi.log`.

### §4.2 Gate 1 — CDP (same scenario, Playwright)

The same blocking-then-timer measurement over CDP
(`connectOverCDP`, one page): a 50 ms timer after a ~45 ms
blocking evaluate resolves in `>= 40` ms. One script or a
section of the BiDi gate — the builder picks the shape, but
the CDP number must be measured and recorded, not assumed
from BiDi (the two servers share the engine entry, but the
CDP dispatch path is a separate call site — §2.1 audit).

### §4.3 Engine unit tests

1. `refresh_now` semantics (two halves, both pinned):
   (a) It fires NO timers by itself: create a 100 ms timer,
   call `refresh_now`, assert no callback ran (no `tick`
   happened, so nothing can have fired — the refresh is a
   clock set, not a tick).
   (b) A timer created AFTER the refresh has `due ≈ fresh_now
   + delay`: capture `fresh_now` from `performance.now()`
   right after the refresh, create the timer, then
   `tick(fresh_now + delay - 1)` fires 0 and
   `tick(fresh_now + delay)` fires 1. (A timer created
   BEFORE the refresh keeps its old `due` — after a refresh
   it may already be overdue in wall time, and a later tick
   fires it. That is correct, not a bug: it IS overdue.
   The test must NOT assert the pre-refresh timer stays
   pending after a post-refresh tick.)
2. The three driven-clock tests pass UNCHANGED (they are
   already in the battery — the builder lists them explicitly
   in the eval §4 as a regression guard, with their file/line
   refs).

### §4.4 Regressions

No new regression script is required (the BiDi gate is a
milestone gate, not a regression — the M112 testcap pattern
applies only to testing-owned gates). Expected regressions
count stays **129**. If the builder judges the gate stable
enough to keep, name it `puppeteer-*.mjs` so it joins the
glob and record the new count (130) in the eval §5.

## §5. Verification (parent, standard)

Own builds (debug + release) → Gate 1 BiDi (§4.1) + CDP
(§4.2) → engine unit tests (the new test + the three
driven-clock tests + neighbours) → battery (must move by
EXACTLY the new-test count; M11 hashes must not move) →
regressions → raw → Gate 3 → probes (modern 11/11 both, old
probe).

## §6. Follow-ups (named, not authorized — the rest of the chain)

- `run_scripts` main-vs-sandboxed order (audit notes in
  `~/workspace/m113-logs-v/m115-audit-notes.md`).
- First-use-tax alternative (audit notes in
  `~/workspace/m113-logs-v/m116-audit-notes.md`).
- Session-scoped preload-script storage (audit notes in
  `~/workspace/m113-logs-v/m117-audit-notes.md`).
- Module namespace identity across realms (unprobed).
- `window.onload` / `body.onload` unification (M110 §6).
- Dedicated-worker realms (`unsupported operation`).
- IDL-set node `on*` with no content attribute (no drain
  trigger).
- `stopPropagation` / `preventDefault` feedback (needs sync
  delivery).
- Synchronous cross-realm delivery (`Rc<RefCell<BoaRuntime>>`
  TabJs refactor).
- Combined CDP+BiDi server (M111 §2.3).
