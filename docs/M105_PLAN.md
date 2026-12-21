# M105 — BiDi `script.callFunction` `awaitPromise` waits in real time (late `waitForSelector` works)

## §0. Context

M103 §7.4 proved the gap with a parent diag
(`parent-bidi-late-verify.mjs`): over BiDi, Puppeteer's
`waitForSelector` on a not-yet-present node fails for ALL
selectors (CSS and `::-p-xpath`), while the same wait works
over CDP. The mechanism is now pinned from the sources:

- Puppeteer's BiDi `Realm.#evaluate`
  (`node_modules/puppeteer-core/lib/puppeteer/bidi/Realm.js:153`)
  ALWAYS passes `awaitPromise: true` to `script.callFunction`.
- `waitForSelector` uses `WaitTask` with the default `mutation`
  polling (`common/WaitTask.js`): it creates a `MutationPoller`
  in the page (`injected/Poller.js`), calls `poller.start()`,
  then calls `poller.result()` — which returns the poller's
  Deferred promise, resolving only when a mutation makes the
  selector match. That `result()` call is a `script.callFunction`
  with `awaitPromise: true`, so the SERVER must wait for the
  promise to settle.
- The promise settles only when the page's timer adds the node
  (timer fires → MutationObserver callback runs → `fn()` finds
  it → deferred resolves). For the timer to fire, the engine
  must pump `tick` with ADVANCING real time.
- Veyra's `await_promise_value`
  (`crates/veyra-js/src/runtime.rs:1670-1714`) does 10 rounds
  of `drain_jobs()` + `tick(Instant::now())` with NO real-time
  wait between rounds: a 500 ms timer never becomes due
  (microseconds pass), so it errors "promise did not settle
  after draining jobs", which both dispatchers map to a host
  error (`veyra-bidi/src/dispatch.rs:1002`,
  `veyra-devtools/src/server.rs:3602`) → WaitTask terminates
  with "Waiting for selector … failed".
- `tick(now)` (`runtime.rs:2425`) sets `state.now = now` and
  fires timers with `due <= now` — so pumping it with a
  sleeping loop DOES advance the virtual clock and fire future
  timers. The fix is a real-time wait, not a new mechanism.

Baselines (M104, parent-verified): battery 1463/1483/1463/52,
TND 73/47, fuzz 2000/2000, cross-check 4534/47; regressions
111/111 (effective), raw 9/9, Gate 3 23/23, probes 11/11 both,
old probe 3/3. BiDi methods 38. Pin: puppeteer-core 25.18.1,
playwright-core 1.65.0.

## §1. Goal

After M105, over BiDi:

1. `page.waitForSelector('#late')` resolves when the page adds
   `#late` after 500 ms (elapsed ≈500 ms, not instant, not a
   timeout) — CSS selector, default `mutation` polling;
2. `page.waitForSelector('::-p-xpath(//div[@id="late"])')`
   resolves the same way;
3. `waitForSelector` with `polling: 100` (interval polling)
   and `polling: 'raf'` also resolve for a late node;
4. an already-present node still resolves immediately;
5. a never-appearing selector still fails with Puppeteer's
   `TimeoutError` after the CLIENT timeout (e.g. 2 s) — and
   the server stays responsive afterwards (a subsequent
   `evaluate` works, proving the wait did not wedge the
   actor);
6. the CDP fast-error contract is UNCHANGED: CDP
   `Runtime.callFunctionOn` / `Runtime.evaluate` with
   `awaitPromise: true` on a promise that waits on a FUTURE
   timer still errors fast ("promise did not settle…"),
   well under 1 s — the M35 documented contract.

## §2. Design

### §2.1 The change: a bounded real-time wait in the await path, BiDi-only

- `BoaRuntime::await_promise_value` gains a real-time wait:
  loop `drain_jobs()` + `tick(Instant::now())`, then if still
  pending, `std::thread::sleep` a short slice (≈5 ms) and
  repeat, until the promise settles or a caller-supplied bound
  elapses. The bound is a parameter (`Option<Duration>` or
  equivalent): `None` = today's behavior (10 rounds, no sleep,
  fast error); `Some(d)` = sleep-sliced waiting up to `d`.
  Check the promise state after EVERY slice — a 500 ms timer
  must resolve the wait at ≈500 ms, not at the bound.
- Thread the bound through the engine: `evaluate_js_awaited` /
  `call_function_on` (and the runtime `eval_awaited` /
  `call_function_on`) gain the timeout parameter (new variant
  or parameter — builder's choice, but the shape must keep
  the CDP call sites on the `None` path with ZERO behavior
  change). Both BiDi entry points that take `awaitPromise`
  (`script.evaluate`, `dispatch.rs:2001`, and
  `script.callFunction`, `dispatch.rs:2087`) pass the bound.
- Bound: **30 s** — matches Puppeteer's default
  `waitForSelector` timeout. Rationale: a node appearing later
  than the driver's own default timeout is outside what the
  driver would wait for; the server must not out-wait the
  client by much (a lingering server command holds the single
  EngineActor thread). After the bound, return the SAME honest
  error string ("promise did not settle after draining jobs")
  — both dispatchers already map it to a host error; the eval
  records the new meaning (timed out after the bound).
- The actor thread IS blocked during the wait — inherent (the
  command is synchronous on the EngineActor thread; nothing
  else runs on it during a command anyway, and the 10 ms idle
  tick doesn't run during a command either). Record it, don't
  engineer around it.
- Interval timers during a long wait fire their callbacks on
  schedule (correct); the gate must include a page with a
  `setInterval` to prove no runaway and prompt return.

### §2.2 What must NOT change

- The CDP await path: same function, `None` bound, fast
  error. Guarded by a NEW CDP gate script (§3.2).
- The 10-round drain for the `None` path; `tick` itself; the
  `is_host_error` message list (the error string stays
  identical, so both dispatchers keep mapping it).
- `MutationObserver` / timer / rAF machinery — reused
  untouched. The WaitTask pollers are Puppeteer's code running
  in the page; Veyra only has to let their promises settle.

### §2.3 Traps

- `Instant::now()` must be re-read EVERY slice (a single
  `now` captured before the loop would never advance the
  timers). The existing code already calls `Instant::now()`
  per round — keep that shape, add the sleep.
- Do NOT busy-loop: sleep between slices. A 5 ms slice keeps
  CPU negligible and resolution fine for 500 ms timers.
- Timers created DURING a tick fire on a LATER tick (M99) —
  the slice loop handles this naturally; don't "fix" it.
- The gate's never-appearing case: Puppeteer's client-side
  timeout fires first (2 s); the server command lingers until
  its 30 s bound. The gate asserts the CLIENT error timing
  and post-timeout server responsiveness — it must NOT wait
  for the server command to finish (there is no BiDi
  cancellation for in-flight commands).
- `page.url()` / navigation during a wait: out of scope.

## §3. Gates

### §3.1 Engine tests (new file `await_promise_wait.rs`, js-gated)

Follow the `hashchange.rs` precedent (`#![cfg(feature =
"network")]`, tests `#[cfg(feature = "js")]` so TND stays 47).
At least:

1. `call_function_on` with the BiDi bound on a promise
   resolved by a 100 ms timer → returns the value, elapsed
   well under the bound (assert elapsed < 2 s and ≥ 80 ms —
   proves real waiting, not instant and not bound-limited).
2. Same call with the `None` (CDP) path on the same 100 ms
   timer promise → errors fast ("promise did not settle…",
   elapsed < 1 s).
3. A promise resolved by a MutationObserver callback (add a
   node after 50 ms, observe, resolve) with the bound →
   returns the value (the WaitTask shape at engine level).
4. `evaluate_js_awaited` with the bound on an already-resolved
   promise → immediate (no sleep).

### §3.2 Gate 1 — new scripts (BiDi main, CDP guard)

- `crates/veyra-bidi/tests/client/puppeteer-wait-for-selector-bidi.mjs`
  (BiDi, the M103 diag shape as a gate): fixture page adds
  `#late` after 500 ms, `#late2` after 1500 ms, and runs a
  100 ms `setInterval` counter. Steps: existing `#early`
  resolves fast; `waitForSelector('#late')` resolves with
  elapsed ≈500 ms; `waitForSelector('::-p-xpath(//div[@id="late2"])')`
  resolves; `waitForSelector('#late', {polling: 100})` on a
  fresh late node resolves; `waitForSelector('#late', {polling:
  'raf'})` resolves; `waitForSelector('#never', {timeout: 2000})`
  rejects with `TimeoutError` after ≈2 s; a subsequent
  `page.evaluate(() => 1)` returns 1 (server responsive);
  the interval counter advanced (timers kept firing during
  waits). Count OK-lines.
- `crates/veyra-devtools/tests/client/cdp-await-promise-timeout.mjs`
  (CDP guard): `Runtime.callFunctionOn` with `awaitPromise:
  true` on a function returning a promise that resolves after
  a 5 s timer → errors fast (elapsed < 1 s, error mentions
  "did not settle"); same via `Runtime.evaluate`. Count
  OK-lines. This pins the CDP contract from §1.6.

Both scripts enter the regressions glob (`cdp-*.mjs` +
`puppeteer-*.mjs`) → suite 111 → 113. Battery math: engine
tests +N → js phases +N each, cross-check +3N.

### §3.3 Gate 2 — battery + fuzz + M11 (unchanged drivers)

Copy ALL drivers from `m104-logs-v/` into `m105-logs/`,
update `L=` in EVERY one FIRST, diff all against the previous
milestone's. `--no-fail-fast` everywhere. Expect: default /
realtext / nodefault each +N, stub 52/0, TND 73/47 with an
EMPTY name-set diff vs M104, fuzz 2000/2000, M11 ✓✓,
cross-check 4534 + 3N.

### §3.4 Gate 3 — regressions + raw + gate3 + probes

Regressions 113/113 (111 + 2 new scripts; Wikipedia flake
needs the standing release-binary proof if it fails), raw 9/9,
Gate 3 23/23, probes 11/11 both, old probe 3/3.

## §4. Deviations, open questions, follow-ups (NOT this milestone)

- No BiDi cancellation for in-flight `script.callFunction`:
  after a client-side timeout the server command runs to its
  30 s bound. Named limitation, not fixed here.
- The 30 s bound is a Veyra choice (matches Puppeteer's
  default); a `waitForSelector` with a client timeout > 30 s
  for a node appearing after 30 s still fails server-side.
  Record it; revisiting needs a client-timeout signal the
  BiDi protocol doesn't carry.
- `evaluateOnNewDocument` / `addPreloadScript` `contexts`
  (M96 §2.8) — still open.
- Inline `onclick` wiring — the OTHER half of El's "gas
  keduanya"; separate milestone (M106), after M105 wraps.
  Do NOT touch it here.

## §5. Deliverables

- Code (await-path bound + threading) + engine tests
  (`await_promise_wait.rs`) + the two Gate 1 scripts, all
  green per §3.
- `docs/AWAIT_PROMISE_WAIT_EVALUATION.md` §§0–6 (plan, design,
  the Puppeteer WaitTask mechanism as verified from the
  sources, deviations, gate tallies with log-file paths). §7
  is parent only — leave the placeholder.
- Logs in `~/workspace/m105-logs/` (builder) with the
  `m104-logs/` layout.
