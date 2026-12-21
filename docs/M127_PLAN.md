# M127 — G2: `evaluate` of a still-pending Promise right after `goto` throws "Execution context was destroyed" (2026-11-23)

## §0. Summary

Testing #3, finding G2: evaluating a Promise-returning expression
immediately after `page.goto()` throws `page.evaluate: Execution
context was destroyed, most likely because of a navigation` —
on all driver modes — while the same evaluate 300 ms later
works, and a synchronous evaluate right after goto works. The
message is a lie: no context was destroyed. The CDP half of
the mechanism is proven (§2.1–§2.3); the BiDi half is open
and must be reproduced with a raw BiDi client before it is
designed (§2.4). The fix direction for CDP is to give CDP
awaited evaluates a real-time wait like BiDi's (M105); the
BiDi fix follows from whatever the capture shows.

## §1. Problem + evidence

- Repro (`~/workspace/jscompat-logs-v/diag-both8.log`, the
  `diag-both8` script): sleep 0 → a synchronous evaluate
  right after goto returns `"unset"` (works); polling a
  Promise-returning evaluate THROWS `page.evaluate:
  Execution context was destroyed, most likely because of a
  navigation.`; sleep 300 → works; sleep 1000 → works.
- Fails in all 4 driver modes per Testing #3 (BiDi + CDP,
  Puppeteer + Playwright shapes).
- The 300 ms cure is the key evidence: if the context were
  really destroyed, waiting would not fix it. The promise
  was simply still pending when the evaluate ran — a timer
  had not fired yet — and the error path, not the context,
  is broken.

## §2. Design (as audited by the parent)

### §2.1 CDP mechanism — PROVEN from code + client source

1. **CDP evaluate uses `await_wait: None`** — the "CDP
   fast-error path". `Runtime.evaluate` arm
   (`crates/veyra-devtools/src/server.rs:3533–3536`) passes
   `None` to `actor.evaluate`; the worker arm
   (`server.rs:3525–3530`) passes `None` to
   `evaluate_worker`. The `EngineCommand::Evaluate` doc
   (`crates/veyra-devtools/src/actor.rs:487–491`) says it
   verbatim: "`None` = the CDP fast-error path".
2. **`drive_await` (`crates/veyra-engine-api/src/lib.rs:2895`)
   with `wait: None` errors immediately** — `let Some(bound)
   = wait else { ... return Err("promise did not settle after
   draining jobs") }` (:2901–2910). No real-time waiting at
   all: "the fast rounds already ran in the start call"
   (doc comment :2882–2893). With `Some(bound)` it
   sleep-slices at 5 ms, ticking all runtimes each round
   until settlement or the bound.
3. **Playwright rewrites the error.** `rewriteError`
   (playwright-core 1.65.0 `coreBundle.js`, offset 1895633)
   rewrites ANY non-JS-evaluate, non-session-closed CDP
   error into "Execution context was destroyed, most likely
   because of a navigation." — so the observed message does
   NOT prove a context was destroyed. It proves only that
   the server returned an error.
4. **Playwright always sends `contextId`** in
   `Runtime.evaluate`; function-form `page.evaluate` goes
   through the utility script + `Runtime.callFunctionOn`
   with `awaitPromise: true` (offset 1898879); a NEW
   `executionContextCreated` marks the old context destroyed
   client-side (offset 1402712). The server's
   `Runtime.evaluate` arm rejects a mismatched `contextId`
   with -32602 (`server.rs:3486–3496`; same check at :3073
   and :3663); `session_context` at `server.rs:1532`.

### §2.2 The sync/async asymmetry — EXPLAINED

A synchronous evaluate's value settles in the fast drain,
so it works. A still-pending Promise hits the fast-error
path and throws. 300 ms later the promise has already
resolved (its timer fired), so the fast drain settles it
and the evaluate works. The asymmetry is the fingerprint
of the `await_wait: None` path, not of a destroyed context.

### §2.3 The navigate-ordering constraint — DO NOT BREAK IT

The server's navigate path deliberately sends
`executionContextCreated` ONLY AFTER the navigate response
(`server.rs:1751–1761` doc comment: "never precede the
navigate response (Gate 2 asserts this)"). The M127 builder
MUST find which gate asserts this and keep it green. If the
fix appears to require emitting `executionContextCreated`
(or the realm equivalent) earlier, adjudicate the gate the
M112 way: if the gate is wrong, correct the gate — but the
ordering rule looks deliberate and load-bearing for
Playwright's client-side context tracking, so do NOT change
it without proving the gate wrong from the client source
and the spec.

### §2.4 BiDi half — OPEN, capture before designing

BiDi passes `BIDI_AWAIT_WAIT` = 30 s
(`crates/veyra-bidi/src/dispatch.rs:63`, used at
:2466/:2475/:2686/:2697 — M105), so the fast-error path
cannot explain a BiDi failure. Candidate: a stale realm id
(the client holds the pre-navigation realm; `realmCreated`
for the new realm is delayed the way
`executionContextCreated` is on CDP — §2.3). The builder
MUST reproduce the BiDi half with a **raw BiDi client**
(no Puppeteer/Playwright in the loop), capture the exact
error (method, code, message, and which realm id was sent),
and then design. Do not design the BiDi fix from the
candidate alone. If the capture shows the server rejecting
a stale realm id, the fix direction is to map/accept it
(or to emit the new realm's `realmCreated` where the WD
requires it) — never to make the client retry blindly.

### §2.5 Fix direction (CDP — pin before writing the gate)

Give CDP awaited evaluates a real-time wait like BiDi's:
pass a bound (the BiDi 30 s bound keeps both paths
symmetric; a smaller bound is acceptable only with a
reason recorded in the eval doc) instead of `None` in the
`Runtime.evaluate` arm AND the worker arm AND the
`callFunctionOn` arm if it passes `None` too (check
`server.rs:3759` — the builder must verify). Design must
address, in the eval doc:

- **Not stalling the tokio server.** Engine calls run via
  mpsc + oneshot; `drive_await` sleep-slices at 5 ms on
  the engine side. State explicitly which thread sleeps
  and why the server stays responsive (M105 already
  solved this shape for BiDi — cite how).
- **Client-side timeouts.** Playwright's own evaluate
  timeout (30 s default) may fire client-side first; that
  is acceptable and must be recorded, not "fixed".
- **Non-awaited evaluates are untouched.** Sync evaluate
  (`awaitPromise: false`) never goes through `drive_await`.
- **The navigate-ordering constraint (§2.3) is untouched.**

### §2.6 Non-goals

- Any change to the navigate event ordering (§2.3).
- Any change to `drive_await`'s `None` contract itself
  (the fast-error path stays for callers that pass `None`
  deliberately — if any remain after this fix, name them).
- The M130 evaluate-hang (pre-existing tabs) — a
  different defect (missed events on attach), not this
  race.
- `page.content()` (M129), `window.onerror` (M128).

## §3. Implementation steps

1. Reproduce the BiDi half with a raw BiDi client; capture
   the exact error; design the BiDi fix from the capture
   (§2.4). The raw client + probe scripts are scratch —
   delete after use (M111 WS-proxy precedent: byte-verbatim
   proxy, 101 only after upstream 101, buffer client bytes
   until then).
2. The CDP fix (§2.5) + the BiDi fix + the spec/client
   citations (§2.1–§2.3).
3. Gates (§4.1): two small driver scripts (BiDi + CDP, in
   the regressions globs), green on the fixed tree;
   negative control (fail on the unmodified tree) recorded.
4. Engine test if the seam is trivial:
   `Engine::evaluate_js_awaited(source, wait)` is directly
   callable — evaluate a Promise that resolves on a timer
   with `wait: None` (expect the fast error) and with
   `wait: Some(...)` (expect the resolved value). The
   builder decides; if no trivial seam exists, the driver
   gates are the proof, recorded explicitly in the eval doc.
   Do NOT invent a new harness for this milestone.
5. Full verification battery (§4.2) on the final tree.
   **Never edit sources while the battery runs** (M121
   lesson).

## §4. Gates

### §4.1 Gate 1 — G2 race, permanent regressions (driver)

- `crates/veyra-bidi/tests/client/puppeteer-g2-race-bidi.mjs`
  (in the `puppeteer-*.mjs` glob) and
  `crates/veyra-devtools/tests/client/playwright-g2-race.mjs`
  (in the `playwright-*.mjs` glob). Local `data:`-URL or
  loopback fixture (no live network); assert, on each
  driver —
  1. `goto` the fixture, then IMMEDIATELY (no sleep)
     evaluate a Promise that resolves on a ~200 ms timer
     with `awaitPromise` — resolves to the expected value,
     does NOT throw (this is the G2 repro).
  2. Same, with a Promise that resolves on a ~2 s timer —
     resolves (the wait is real-time, not just the fast
     drain).
  3. A synchronous evaluate right after goto still works
     (regression guard for the existing behavior).
  4. A Promise that REJECTS right after goto surfaces the
     rejection (not a timeout, not a context error) —
     the error path still distinguishes rejection from
     pending.
  5. A second Promise evaluate immediately after the
     first, same tab — resolves (no one-shot state left
     behind by the wait).
- Negative control: both scripts MUST fail on the
  unmodified tree (the CDP half throws the "Execution
  context was destroyed" message; the BiDi half fails
  with whatever the §2.4 capture shows); record the exact
  failure in the eval doc.
- The existing Gate 2 (navigate-response ordering, §2.3)
  MUST stay green — run it explicitly and record it.

### §4.2 Gate 2 — full parent verification suite (parent runs these)

Builds debug + release exit 0 (warnings = the 3 pre-existing
only); battery default/realtext/nodefault/stub/TND/fuzz/M11;
regressions; raw; Gate 3; modern probes 11/11 both drivers;
old probe 3/3 as-run. **Battery tallies:** if the builder adds
engine tests, the tallies move by exactly that count × 3 phases
(same discipline as M122–M126) — report the exact numbers; if
the delta differs, stop and investigate. If no engine tests
are added, tallies must match M126 exactly
(1572/1592/1572/52, cross-check 4861/47). Regressions move
145 → **147** (the two new scripts: +1 bidi glob, +1 devtools
glob) — verify the count, do not wave it through.

## §5. Risks

- **A long server-side wait starving the actor.** Bounded by
  §2.5 — the design must state which thread sleeps. If any
  test shows a second command stalling behind a pending
  await, the milestone is RED.
- **The fix masking a real context-destroyed error.** The
  error text is unchanged; only the wait changes. A genuinely
  destroyed context still errors (via the `contextId`
  check, §2.1(4)) — gate check 4 and the Gate 2 run pin
  this.
- **BiDi capture surprises.** If the raw BiDi capture shows
  a different mechanism than the stale-realm candidate
  (§2.4), the BiDi design must follow the capture, even if
  it changes the fix shape. Record the capture verbatim in
  the eval doc.

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§134**, ARCHITECTURE **§3.130**.
Eval doc: `docs/G2_RACE_EVALUATION.md` (§§0–6 builder,
§7 parent, §8 logs). Builder logs `~/workspace/m127-logs/`;
parent logs `~/workspace/m127-logs-v/`. **Builder logs live in
`m127-logs/`, NEVER in `m127-logs-v/`.** Copy ALL drivers from
`~/workspace/m126-logs-v/` and update the hardcoded `L=` in
EVERY one FIRST, then diff all of them against the previous
milestone's. The `L=` line is `L=$HOME/workspace/m127-logs` —
read the `grep ^L=` output itself before running suites
(M119/M120/M121/M122 lesson).

## §7. [PARENT — to be written by the parent agent]

## §8. [LOGS — builder fills in paths + commands]
