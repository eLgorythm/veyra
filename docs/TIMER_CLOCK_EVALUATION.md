# M114 EVALUATION — Timer-clock staleness (refresh `now` at engine entry points)

## §0. Summary

M114 closes the M111 §2.7 named follow-up: a 50 ms `setTimeout`
could resolve in 2–7 ms after a blocking command, because
`HostState.now` was refreshed ONLY by `tick()` and a blocking
command starves the idle tick. The fix refreshes every live JS
runtime's clock at engine command start — one choke point, the
engine-actor loop shared by BiDi and CDP — via a new
`BoaRuntime::refresh_now()` primitive (a clock set, not a tick:
fires NO timers, drains NOTHING). The three driven-clock unit
tests pass UNCHANGED, which the M111 runtime-layer fix could
not achieve.

Gate 1 BiDi: **5/5 exit 0** (main awaitMs 56, sandbox awaitMs
56, `performance.now()` delta 49.90, control 55, iso ✓). CDP
measurement: **3/3 exit 0** (timer after block 67 ms, perf
delta 47.67, control 67 ms). New engine tests: 2/2; the three
driven-clock guards green unchanged. Battery 1535/1555/1535/52,
TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check 4750/47.
Regressions 130/130, raw 11/11, Gate 3 23/23, probes 11/11
both + old probe PASS via proof. Suite 146 → 148.

## §1. What the plan asked for (and the audit it carried)

Plan `docs/M114_PLAN.md` §1 (parent-verified): `HostState.now`
is set at creation and ONLY in `BoaRuntime::tick(now)`
(runtime.rs:2958); timer creation computes
`due = borrowed.now + delay` (bindings.rs:5357);
`performance.now()` reads `state.now` (bindings.rs:5447);
`tick_js(now)` (lib.rs:2528) ticks ALL runtimes, driven by the
actor loop's `rx.recv_timeout(TICK_INTERVAL)` (actor.rs:1717 →
2617) plus lib.rs:2668. A command being processed blocks
`recv_timeout`, so no tick runs during it — a timer created
after a 45 ms block gets a `due` already ~45 ms in the past in
wall time and fires at the next tick, 2–3 ms later (M111 §2.7:
3 ms after a 45 ms block; main realm same).

The constraint (§1.2): do NOT refresh inside runtime `eval`
or any `BoaRuntime` JS entry point — the M111 runtime-layer
fix was implemented, verified, then REVERTED because it breaks
the three driven-clock tests (`timers_interval_repeats_and_
clear_cancels` runtime.rs:4365, `timers_zero_interval_does_
not_spin` runtime.rs:4378, `performance_now_increases_and_
time_origin_stable` raf_rect.rs:167). Those three must keep
passing UNCHANGED.

## §2. What shipped — and the call-graph audit (§2.1 required it)

### §2.1 The audit: one choke point exists, and it is the actor loop

Enumerated engine entry points (all verified by code read):

- **BiDi**: `crates/veyra-bidi/src/dispatch.rs` → every
  handler ends in `state.actor.<method>(...)` (e.g.
  `call_function_on`, `evaluate`) → `EngineActor::send`
  (`EngineCommand`) → the engine thread.
- **CDP**: `crates/veyra-devtools/src/server.rs` dispatches to
  the same `EngineActor` (started once per server process,
  `EngineActor::start`); CDP handlers send `EngineCommand`
  variants over the same channel.
- **Engine input**: BiDi `input.performActions` and CDP
  `Input.dispatchMouseEvent` / `dispatchTouchEvent` /
  `dispatchKeyEvent` / `insertText` / `Input.dispatchMouseEvent`
  (wheel) → `EngineCommand::DispatchMouseEvent` /
  `DispatchTouchEvent` / `WheelScroll` / `DispatchKeyEvent` /
  `InsertText` → `Engine::dispatch_event` / `dispatch_click`
  (lib.rs:2941) → `after_js()` drains.
- **Navigation**: `EngineCommand::Navigate` / `Reload` /
  `NavigateToHistoryEntry` / `CreateTarget` →
  `Engine::navigate*` → `load_html_impl` → `run_scripts` →
  timers created by page scripts.
- **Everything else**: the remaining ~60 `EngineCommand`
  variants (cookies, DOM, screenshot, network, storage,
  `AddInitScript`, `BringToFront`, `Ping`, …) all funnel
  through the same `match cmd` in `engine_thread_main`
  (actor.rs:1717).

There is exactly ONE `Engine` instance per server process,
owned by `engine_thread_main` (`crates/veyra-devtools/src/
actor.rs`); no server code calls `Engine` methods directly
(verified: the only `Engine::new` outside tests is the actor
loop's own). So the shared choke point is the top of the
`Ok(cmd)` arm, before the `match cmd` — the refresh was
placed there, not at each entry point.

- The idle arm (`Err(RecvTimeoutError::Timeout)`) already
  calls `tick_js(Instant::now())`, which sets `now` — no
  refresh needed or added there.
- Non-JS commands (`GetVersion`, `ListTargets`, `Ping`, …)
  also refresh: harmless (a clock set over the live-runtime
  map; empty when no document is loaded) and keeps the choke
  point unconditional — no per-command allow-list to rot.
- The refresh covers ALL tabs (`js_runtimes` keys, sorted —
  the same set `tick_js` covers), main runtime + every sandbox
  runtime of each tab. A command on one tab must not leave
  another tab's clock stale; the cost is one `Instant::now()`
  per live runtime.

### §2.2 The change (3 files + 2 tests + 2 gate scripts)

- `crates/veyra-js/src/runtime.rs:2965` — new
  `BoaRuntime::refresh_now()`: `self.state.borrow_mut().now =
  Instant::now()`, fires NO timers, drains NOTHING. Placed
  immediately before `tick`, with a doc comment stating the
  constraint (called ONLY from the engine layer at command
  start; never from `eval` / any runtime JS entry point).
- `crates/veyra-js/src/runtime.rs:4059` — no-`js` stub
  `refresh_now(&mut self) {}` next to the stub `tick`, so the
  no-default build compiles (the stub `BoaRuntime` must mirror
  every method `Engine` calls, as `tick` already does).
- `crates/veyra-engine-api/src/lib.rs:2563` — new
  `Engine::refresh_js_clocks(&mut self)`: iterates all tabs'
  runtimes (main + sandboxes) and calls `refresh_now()` on
  each. Placed immediately after `tick_js`, mirroring its
  iteration shape.
- `crates/veyra-devtools/src/actor.rs:1719` — the actor loop
  calls `engine.refresh_js_clocks()` at the top of the
  `Ok(cmd)` arm, before `match cmd`. Minimal-diff form: the
  arm became a block (`Ok(cmd) => { refresh; match cmd { … }
  }`); the ~60 inner arms keep their existing indentation
  (one level shallower than the new nesting — cosmetic only,
  compiles clean; a 900-line reindent was judged worse than
  the stale indent).
- `crates/veyra-js/src/runtime.rs` tests — two new tests
  (§4.3): `refresh_now_fires_no_timers` and
  `refresh_now_anchors_post_refresh_timer_due`.

### §2.3 `await_promise_value` interaction — verified, not assumed

`drive_await` (lib.rs:2668, M105/M111) pumps
`tick_js(Instant::now())` every 5 ms round and polls the
awaiting runtime. The refresh happens ONCE at command start,
BEFORE `eval_awaited_start` creates the timer, so the awaited
timer's `due` is fresh; each pump round then sets `now` from
its own `Instant::now()` argument. There is no double-refresh
(the refresh fires nothing; `tick` does not call the refresh)
and no skip (the timer-creating command is itself a command,
refreshed at its start). Confirmed empirically: BiDi gate
(1)/(2) resolve in 56 ms via the await path (see §4.1).

### §2.4 What the fix does NOT change

- `performance.now()` in the server path now jumps forward by
  the blocking command's duration between two evaluates. That
  is CORRECT per spec (wall-clock-based) and matches the M111
  diagnostic probes (52–79 ms). The driven-clock contract is
  a TEST-HARNESS contract for the raw runtime, not a server
  contract: the unit tests call `runtime.eval` directly and
  never go through the actor loop, so they never see the
  refresh — the three guards pass UNCHANGED (§4.3).
- Intervals rescheduled at tick use the tick's `now` —
  unaffected. Overdue timers fire at the next tick — correct
  (they ARE overdue). No timer fires early and none is lost:
  the refresh only moves `now` forward to wall time; a timer
  whose `due` is in the future stays in the future. A timer
  created BEFORE the refresh keeps its old `due` — after a
  refresh it may already be overdue in wall time, and a later
  tick fires it (correct, not a bug; the §4.3(b) test asserts
  nothing about a pre-refresh timer after a post-refresh tick).

## §3. Deviations from the plan (with reasons)

1. **CDP measurement shape (§4.2).** The plan allowed "one
   script or a section of the BiDi gate". A Playwright
   `page.evaluate` of a promise over CDP CANNOT measure the
   timer: the CDP await path is fast-error BY DESIGN (M105,
   pinned by `cdp-await-promise-timeout.mjs` — a promise
   waiting on a future timer never settles over CDP; the
   real-time wait is BiDi-only). The first attempt threw
   Playwright's "Execution context was destroyed, most likely
   because of a navigation" at the timer evaluate (the block
   evaluate before it passed — isolated with a throwaway
   probe, `zz-probe-timer-cdp.mjs`, deleted after use). The
   CDP measurement is therefore raw-WS CDP
   (`timer-clock-cdp-measure.mjs`): the timer is created by a
   SYNC `Runtime.evaluate` and observed by polling a flag
   with sync evaluates; wall time is measured in Node.
   Finding from that rewrite: a tight 5 ms poll loop STARVES
   the idle tick (`recv_timeout(10 ms)` never fires while
   commands keep arriving, so `tick_js` never runs and the
   timer never fires — first poll run: "timer never fired
   within 5s"). The poll interval is 15 ms, leaving a >10 ms
   idle window every cycle; the timer then fires. Recorded
   here because any future CDP-side poller must respect it.
2. **Gate kept as a permanent regression (§4.4).** The BiDi
   gate is named `puppeteer-timer-clock-bidi.mjs`, so it joins
   the `puppeteer-*.mjs` regression glob: regressions 129 →
   **130**. The CDP measurement stays a one-off script
   (`timer-clock-cdp-measure.mjs`, no glob prefix — precedent:
   `capture-*.mjs`, `probe-*.mjs` in the same dir).
3. **Build note (process, not code).** The first BiDi gate run
   failed 1/5 on a STALE debug binary: the debug build had
   listed only the four library crates, not `veyra-cli` (the
   binary) — the gate spawns `target/debug/veyra`. That run
   is a useful NEGATIVE CONTROL: it reproduced the M111
   symptom exactly on the unfixed binary (main awaitMs 3,
   sandbox awaitMs 4, perf delta 0, control awaitMs 2), which
   proves the gate discriminates. After a workspace-wide
   `cargo build --offline` (debug binary rebuilt) the same
   script went 5/5. Lesson: gate scripts run the BINARY —
   build the workspace, not just the libraries (same trap as
   M59, restated for M114).

## §4. Gates

### §4.1 Gate 1 — BiDi: `puppeteer-timer-clock-bidi.mjs`, 5/5 exit 0

Log: `~/workspace/m114-logs/gate1-bidi.log` (re-run with
values printed).

| # | Assertion | Measured |
|---|-----------|----------|
| (1) | main timer after ~45 ms block resolves >= 40 ms | **awaitMs 56**, result "done" |
| (2) | sandbox (`iso`) timer after block resolves >= 40 ms | **awaitMs 56**, result "done" |
| (3) | `performance.now()` advances >= 40 ms across the block | **delta 49.90** (292.00 → 341.90) |
| (4) | control timer without block resolves >= 40 ms | **awaitMs 55**, result "done" |
| (5) | sandbox sees no main globals | ✓ (`typeof __timerGate === "undefined"`) |

Negative control (stale pre-fix binary, same script):
(1) 3 ms, (2) 4 ms, (3) delta 0, (4) 2 ms, (5) ✓ — the M111
symptom reproduced exactly, then fixed by the rebuild.

### §4.2 Gate 1 — CDP: `timer-clock-cdp-measure.mjs`, 3/3 exit 0

Log: `~/workspace/m114-logs/gate1-cdp.log`. Raw-WS CDP
(see §3.1 for why not Playwright `page.evaluate`).

| # | Assertion | Measured |
|---|-----------|----------|
| (1) | CDP timer after block fires after >= 40 ms wall | **awaitMs 67** |
| (2) | CDP `performance.now()` advances >= 40 ms across the block | **delta 47.67** (652.05 → 699.72) |
| (3) | CDP control timer without block fires after >= 40 ms wall | **awaitMs 67** |

The CDP numbers are ~10 ms above BiDi's: the poll loop
observes the fire at the first poll after the due tick
(15 ms poll interval + 10 ms tick granularity), not at the
fire itself. The threshold is a lower bound, so the
observation delay is on the safe side.

### §4.3 Engine unit tests

- `refresh_now_fires_no_timers` (runtime.rs) — create a
  100 ms timer, call `refresh_now`, assert no callback ran
  (`n` still 0; no `tick` happened). ✓
- `refresh_now_anchors_post_refresh_timer_due` (runtime.rs)
  — refresh, capture `fresh_now` from `performance.now()`
  (recovered to an `Instant` via the shared `time_origin`),
  create a 100 ms timer, `tick(fresh_now + 99 ms)` fires 0,
  `tick(fresh_now + 100 ms)` fires 1. ✓
- The three driven-clock guards, UNCHANGED (regression guard,
  listed explicitly per plan §4.3):
  - `timers_interval_repeats_and_clear_cancels`
    (runtime.rs:4365) ✓
  - `timers_zero_interval_does_not_spin` (runtime.rs:4378) ✓
  - `performance_now_increases_and_time_origin_stable`
    (crates/veyra-js/tests/raf_rect.rs:167) ✓
- Neighbours: `veyra-js --lib` **156/156** (was 154 — exactly
  +2, the new tests); `veyra-bidi --lib` **81/81**;
  `raf_rect` integration **9/9**. Full timer family
  (`timers_*`): 5/5.

## §5. Verification tallies (builder runs; parent verifies independently)

- Builds: debug + release exit 0. Warnings: 3, all
  pre-existing (`unused mut` bindings.rs:884/905,
  observer.rs:215 — untouched by M114, same as M112/M113).
  Note the §3.3 build trap: the first debug build listed
  only the four library crates, so `target/debug/veyra`
  (the binary the gates spawn) was stale; a workspace-wide
  `cargo build --offline` rebuilt it.
- Gate 1 BiDi (§4.1): **5/5 exit 0** — main 56 ms, sandbox
  56 ms, perf delta 49.90, control 55 ms, iso ✓.
- Gate 1 CDP (§4.2): **3/3 exit 0** — timer after block
  67 ms, perf delta 47.67, control 67 ms.
- Engine tests: new 2/2; three driven-clock guards
  UNCHANGED (§4.3); `veyra-js --lib` **156/156** (was 154);
  `veyra-bidi --lib` **81/81**; `raf_rect` **9/9**.
- Battery (`~/workspace/m114-logs/battery-*.log`, all
  `--no-fail-fast`): default **1535/0** (M113: 1533 → +2
  exactly, the new tests), realtext **1555/0** (M113: 1551 →
  +2 new + 2 known flakes green again — see below),
  nodefault **1535/0** (+2), stub **52/0**, true-nodefault
  **73/47** (exit 101 expected — the 47 pre-existing
  js-dependent failures), fuzz **2000/2000** (0 panics;
  slowest 30,167 µs cold #0), M11 style ✓✓ geometry ✓✓
  (hashes unmoved). Cross-check **4750/47**
  (1535+1555+1535+52+73; M113 4742/47 as-run).
  - Realtext +4 explained: the M113 realtext run had 2
    FAILED in one binary — the KNOWN flakes
    `microbenchmark_split_sane` +
    `m18_microbenchmark_split_sane` (138 passed / 2 failed).
    In M114 that binary is 140/140. So +2 is the new tests
    and +2 is the flakes resolving, not a behavior change.
- Regressions: **130/130** (M113: 129 → +1, the new
  `puppeteer-timer-clock-bidi.mjs` gate, kept per §3.2).
- Raw: **11/11**. Gate 3: **23/23**.
- Probes: modern **11/11 both drivers** (22 ×
  `firstFailure: null`); old probe 2/3 as-run — Wikipedia
  goto hit the KNOWN 10 s DEBUG-binary timeout flake.
  Proof (`old-probe-proof.log`, release binary + 30 s
  timeout, copy diff-verified, deleted after): **3/3**,
  Wikipedia goto 12,836 ms, innerText 109,512,
  textContent 146,729 (baseline ~146k holds).
- Suite: 146 → **148** (+2 new engine tests).

[§5 filled by builder; parent verification pending.]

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

## §7. PARENT VERIFICATION (2026-11-21 ~23:53 WIB) — M114 DONE

### §7.1 Code audit — the choke point is real

- `refresh_now` (runtime.rs:2965) is a one-liner —
  `self.state.borrow_mut().now = Instant::now()` — a pure
  clock set, fires nothing, drains nothing. The doc comment
  states the constraint (engine layer only, never from
  `eval`). Stub at 4059. No `eval` / runtime JS entry point
  calls it: the only callers in the repo are
  `refresh_js_clocks` and the two new tests (grep-verified).
- `refresh_js_clocks` (lib.rs:2563) iterates all tabs sorted,
  main runtime + every sandbox runtime — the same set
  `tick_js` covers. Placed immediately after `tick_js`,
  mirroring its iteration shape.
- Actor loop (actor.rs:1731): `engine.refresh_js_clocks()`
  at the top of the `Ok(cmd)` arm, before `match cmd`. Both
  servers funnel through this loop — `EngineActor::start` is
  called by the CDP server (server.rs:186) and the BiDi
  server (server.rs:228, 270). `Engine::new` in production
  is reached only via the `Default` impl (lib.rs:6629) used
  by the actor loop; every other call site is a test. The
  §2.1 choke-point claim is VERIFIED, not taken on trust.
- Cosmetic, accepted as-is: the ~60 inner arms keep their
  old indentation (one level shallower than the new nesting
  — visible in the `match cmd {` / `EngineCommand::GetVersion`
  lines). Compiles clean; a 900-line reindent would be worse.
- Line-ref correction (record, not a defect): the plan and
  the eval §4.3 cite the driven-clock tests at
  runtime.rs:4365/4378 — those were the pre-M114 positions.
  They now sit at **4386/4399** (shifted +21 by M114's
  insertions above them). raf_rect.rs:167 unchanged. The
  tests themselves are byte-identical in behavior — they
  pass UNCHANGED, which is the point.

### §7.2 Gates — parent re-runs, own numbers

- Gate 1 BiDi (`puppeteer-timer-clock-bidi.mjs`), log
  `~/workspace/m114-logs-v/gate1-bidi.log`: **5/5 exit 0** —
  (1) main awaitMs **55**, (2) sandbox awaitMs **55**,
  (3) perf delta **48.65** (294.74 → 343.39), (4) control
  awaitMs **54**, (5) iso ✓. (Builder: 56/56/49.90/55 —
  same shape, 1 ms of jitter.)
- Gate 1 CDP (`timer-clock-cdp-measure.mjs`), log
  `~/workspace/m114-logs-v/gate1-cdp.log`: **3/3 exit 0** —
  (1) awaitMs **66**, (2) perf delta **47.34** (647.85 →
  695.19), (3) control **67**. (Builder: 67/47.67/67.)
- The gate discriminates: the builder's stale-binary
  negative control (3/4 ms, delta 0) reproduced the M111
  symptom exactly on the unfixed binary — the same script
  then went 5/5 after the workspace-wide rebuild. That is
  the right shape of evidence, and the M59 lesson
  (build the BINARY, not just the libraries) is restated
  correctly in §3.3.

### §7.3 Unit tests — parent re-runs

- New tests 2/2 (`refresh_now_fires_no_timers`,
  `refresh_now_anchors_post_refresh_timer_due`).
- The three driven-clock guards pass UNCHANGED:
  `timers_interval_repeats_and_clear_cancels`,
  `timers_zero_interval_does_not_spin`,
  `performance_now_increases_and_time_origin_stable`
  (raf_rect) — each 1/1 in its own filtered run.
- `veyra-js --lib` **156/156** (was 154 — exactly +2),
  `veyra-bidi --lib` **81/81**.

### §7.4 Battery — parent re-runs (robust grep-sum tally)

Logs `~/workspace/m114-logs-v/battery-*.log`, all
`--no-fail-fast`: default **1535/0**, realtext **1555/0**,
nodefault **1535/0**, stub **52/0**, TND **73/47**
(exit 101 expected), fuzz **2000/2000** (0 panics,
slowest 11,551 µs #0), M11 style ✓ geometry ✓ (hash
tests pass = hashes unmoved). Cross-check **4750/47**
(1535+1555+1535+52+73). Matches the builder exactly.
Realtext 1555/0 with ZERO failures this run — the two
M113 microbenchmark flakes were green here, consistent
with the builder's +4 explanation (+2 new tests, +2
flakes resolved).

### §7.5 Regressions / raw / Gate 3 / probes — parent re-runs

- Regressions: **129/130 as-run**; the one failure is
  `playwright-wikipedia.mjs` — goto timeout 10 s on the
  DEBUG binary (log `reg-playwright-wikipedia.mjs.log`:
  `FAIL: goto failed: page.goto: Timeout 10000ms
  exceeded`). The STANDING Wikipedia flake. Proof per
  the standing rule (copy in client dir,
  `10_000`→`30_000` + release binary, diff-verified =
  only timeout + binary lines + the comment that names
  the timeout, run, delete): **exit 0, goto 11,200 ms,
  bodyChars 146,731** (log
  `~/workspace/m114-logs-v/old-probe-proof.log`);
  proof copy deleted. Effectively **130/130**. Note the
  load-dependence, which strengthens the flake
  diagnosis: in the SAME run the old probe
  (`playwright-probe.mjs`) passed **3/3 as-run** with
  Wikipedia goto **9,192 ms** (innerText 109,512,
  textContent 146,729) — 9.2 s against a 10 s timeout.
  The regression script ran under heavier batch load
  and crossed it. Not a regression.
- Raw: **11/11**. Gate 3: **23/23**.
- Modern probes: **11/11 both drivers** (11 ×
  `firstFailure: null` in each driver log). The
  `pageErrors` are the known ones (`self is not
  defined` on react.dev/nextjs.org — M99 §5 follow-up;
  ResizeObserver/matchMedia still absent — known gaps).

### §7.6 Deviations — adjudicated

1. **CDP raw-WS shape — ACCEPTED.** The plan allowed
   the builder to pick the shape, and the reason is
   real: the CDP await path is fast-error by design
   (M105, pinned by `cdp-await-promise-timeout.mjs`),
   so a Playwright promise evaluate cannot measure
   the timer. The 15 ms poll interval is not arbitrary
   — the 5 ms poll starving the idle tick is a genuine
   new fact (a tight poll loop keeps `recv_timeout`
   from ever firing, so `tick_js` never runs and the
   timer never fires). Any future CDP-side poller must
   respect it; it is recorded in §3.1 and now here.
2. **Gate kept as regression (130) — ACCEPTED.** The
   gate is stable and discriminating (see §7.2); the
   CDP script stays one-off, per precedent.
3. **Stale-binary first run — process note, not a
   defect.** The negative control it produced is
   valuable evidence (see §7.2).

### §7.7 Verdict

**M114 DONE.** The M111 §2.7 staleness is closed at the
engine layer with the minimal primitive the plan asked
for, the driven-clock contract survives untouched, and
every tally the builder reported reproduces exactly on
independent parent runs. Suite **146 → 148**. Next in
the chain: `run_scripts` order (audit notes in
`~/workspace/m113-logs-v/m115-audit-notes.md`).
