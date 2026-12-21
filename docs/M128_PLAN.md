# M128 — F1: `window.onerror` is never invoked for uncaught page-script errors (2026-11-23)

## §0. Summary

Testing #3, finding F1: a page script that throws at load
(`basic-script.html` throws `boom-1`) leaves both
`window.onerror` and an `error` event listener on `window`
empty. The error IS recorded — into `script_errors`
(`runtime.rs:1447`) — and the automation level works
(`pageerror` fires on both paths, M96). What is missing
is the page-level dispatch: no `error` event is ever
dispatched at `window` for a page-script throw, and
`window.onerror` is never invoked. The fix hooks the
EXECUTOR page-script path (NOT driver evaluate — Chrome
does not fire `window.onerror` for DevTools evaluate
errors) and dispatches an `error` event at `window` with
`ErrorEvent` semantics: call `window.onerror(message,
source, lineno, colno, error)` and fire `error` listeners.

## §1. Problem + evidence

- Repro (Testing #3, `jscompat-logs-v/diag2.log`):
  `basic-script.html` throws `boom-1` at load;
  `window.onerror` (set before the throw) and an `error`
  event listener on `window` both stay empty; the `onerror`
  slot itself works when called directly; automation
  `pageerror` fires on both paths (log `diag2.log`).
- The `window.onerror` slot EXISTS as a plain
  `EventHandler` (M101, `EVENT_HANDLER_NAMES`
  `bindings.rs:7387` includes `"error"`; the M101 comment
  is verbatim: "`onerror` (`OnErrorEventHandler`)...
  get the plain `EventHandler` treatment — store + fire
  as a listener, no `ErrorEvent` semantics, no
  return-value suppression" — ErrorEvent semantics were
  explicitly deferred to this milestone).
- NO window.onerror invocation path exists in `veyra-js`
  (only `call_worker_onerror`, `runtime.rs:2073` →
  `worker_bindings.rs:1315`, worker scope).

## §2. Design (as audited by the parent)

### §2.1 Where the errors live — PROVEN from code

- Uncaught page-script errors are RECORDED into
  `script_errors` (`runtime.rs:1447`, owned vec; staging
  drained by `drain_staging`:1468–1472;
  `record_script_error`:1490–1491; `BoaRuntime::eval`
  :2091–2100 converts via `boa_error_to_js` and pushes
  to `errors_staging`). The executor's classic-script arm
  relies on this recording and must not record the same
  error a second time (`executor.rs:386` comment verbatim,
  M96).
- `JsError` (`runtime.rs:129–133`) has exactly three
  fields: `message: String`, `filename: Option<String>`,
  `line: Option<u32>`. There is NO column and NO error
  object. `boa_error_to_js` (`runtime.rs:1451–1457`)
  sets message (from `err.to_string()`) + filename only.
- **`JsError.line` is NEVER populated** — no code in
  `veyra-js` sets it (`line: None` in the constructor;
  `boa_error_to_js` never touches it). The builder MUST
  check whether Boa's error exposes a location (span /
  line in the message string) and record the finding:
  the honest default is `lineno = line.unwrap_or(0)`,
  `colno = 0` always (no column exists anywhere in the
  codebase). Do NOT assert a real line number in any
  gate unless the builder extracts one from Boa and
  proves it.

### §2.2 The pattern to copy — `call_worker_onerror` (PROVEN)

`worker_bindings.rs:1315` (`call_worker_onerror`, invoked
from `runtime.rs:2073`): builds an `EventState`
(`"error"`, non-bubbling), wraps it, sets a plain
`message` data property, dispatches via
`dispatch_event_at_window_local`. Its doc comment is
verbatim: "dispatch an `error` event at the worker
global, carrying the error message as a plain `message`
data property — the dispatch runs both
`addEventListener("error")` listeners and the `onerror`
IDL handler, in registration order. A throwing handler
records a script error and never stops the others."

For the window path the builder must answer, from
reading the dispatch code (not from this plan):

1. **How is the `onerror` IDL handler invoked?** The
   M101 treatment is "store + fire as a listener" — if
   the machinery invokes it with the event object as a
   single argument, that is the WRONG shape for
   `window.onerror`, which the standard calls with
   `(message, source, lineno, colno, error)`. Read
   `dispatch_event_at_window_local` + the IDL handler
   invocation path and decide: either extend the dispatch
   to call `onerror` with 5 args for `error` events at
   window, or invoke it through a dedicated call. Record
   the mechanism in the eval doc.
2. **Event object shape.** Is there an `ErrorEvent`
   JS constructor/binding to use? If not, the honest
   default is the worker pattern extended: data
   properties `message`, `filename`, `lineno`, `colno`,
   `error` on the event object. Record which shape ships.
3. **The 5th argument, `error`.** `JsError` carries no
   thrown value (same "no live error object is retained"
   principle as M96's exceptionDetails). The honest
   default is `undefined` — unless the builder finds
   the thrown Boa value reachable at the dispatch site
   without a new retention mechanism. Record the choice
   and why; do NOT fabricate an Error object from the
   message string.
4. **Return-`true` suppression.** Verify what, if
   anything, the return value suppresses in Veyra today
   (the M101 comment says "no return-value suppression").
   If Veyra has no default error logging, `return true`
   is a no-op — record that. It MUST NOT suppress the
   automation `pageerror` / `exceptionDetails` path
   (M96 gates must stay green).

### §2.3 Where to hook — the EXECUTOR page-script path, NOT driver evaluate

- The hook belongs where page scripts run and their
  errors surface: the executor's `run_scripts`
  (`executor.rs:319`, `ScriptRunOutcome.errors`) as
  consumed by the engine (`Engine::run_scripts`,
  `crates/veyra-engine-api/src/lib.rs:2560–2630` — init
  errors + page errors merged into `outcome.errors`,
  then `after_js()`), or inside the executor per error.
  The builder decides the exact seam; the constraint is
  absolute: **driver evaluate must NOT dispatch**.
  `BoaRuntime::eval` is the shared primitive for both
  paths — hooking there would fire `window.onerror`
  for DevTools evaluates, which Chrome does not do.
  The M96 exceptionDetails / `pageerror` behavior is
  UNCHANGED.
- **Scope decisions (record each in the eval doc):**
  - Tier 1 = classic inline + external page scripts at
    load (the Testing #3 repro). Module-script throws
    (executor `ScriptKind::Module`, `outcome.errors`
    + `modules_failed`) — include if the same seam
    covers them, else record as follow-up.
  - Timer / inline-handler throws — include ONLY if
    the same seam covers them trivially; otherwise
    follow-up (the seam is the page-script run, not
    the timer pump).
  - Init (preload) scripts — `run_scripts` is also
    called for them (`lib.rs:2582`/`2595`, merged into
    `init_errors`). Default: do NOT dispatch for init
    scripts (page scripts only) — record the decision
    and the reason (they run pre-document in some
    cases); if the builder proves Chrome dispatches
    for them AND the seam is the same, it may include
    them with the proof cited.
  - Sandbox realms — `run_scripts` is called per
    runtime (main + sandboxes), so a per-runtime hook
    covers both; the `error` event fires at THAT
    realm's window. Record the behavior + a gate check
    if trivial.

### §2.4 Non-goals

- Any change to the M96 automation path (`pageerror`,
  `exceptionDetails`, `script_errors` recording,
  `Runtime.exceptionThrown`).
- `ErrorEvent` JS constructor as a standalone feature
  (only the event object shape in §2.2(2), if needed
  for the dispatch).
- Driver-evaluate errors firing `window.onerror`.
- F2–F4 / G2 (done) and M129/M130 (later in the chain).

## §3. Implementation steps

1. Read the dispatch code (`dispatch_event_at_window_local`
   + IDL handler invocation) and answer §2.2(1)–(4) in
   the eval doc BEFORE writing the dispatch.
2. Check whether Boa exposes a line (and whether the
   thrown value is reachable at the dispatch site) —
   record per §2.1/§2.2(3).
3. The hook (§2.3) + the scope decisions (§2.3).
4. Gates (§4.1): two small driver scripts (BiDi + CDP,
   in the regressions globs), green on the fixed tree;
   negative control (fail on the unmodified tree)
   recorded. M96 gates must stay green (covered by the
   full regression run).
5. Engine test if the seam is trivial (run a throwing
   script through `run_scripts` on a runtime with a
   handler installed, read a marker the handler sets).
   The builder decides; if no trivial seam exists, the
   driver gates are the proof, recorded explicitly in
   the eval doc. Do NOT invent a new harness for this
   milestone.
6. Full verification battery (§4.2) on the final tree.
   **Never edit sources while the battery runs** (M121
   lesson).

## §4. Gates

### §4.1 Gate 1 — window.onerror, permanent regressions (driver)

- `crates/veyra-bidi/tests/client/puppeteer-window-onerror-bidi.mjs`
  (in the `puppeteer-*.mjs` glob) and
  `crates/veyra-devtools/tests/client/playwright-window-onerror.mjs`
  (in the `playwright-*.mjs` glob). Local loopback
  fixture only (no live network): an early script sets
  `window.onerror` + an `error` listener (recording
  calls into `window.__onerrorCalls` /
  `window.__errorEvents`), a later inline script throws
  `boom-1`, an external script throws `boom-2`. Assert,
  on each driver —
  1. `window.onerror` was called for the inline throw,
     with `message` containing `boom-1` and `source`
     the page URL (assert `lineno`/`colno` ONLY as the
     builder's §2.1 finding supports — if the line is
     never populated, assert `lineno === 0` and record
     it as the honest fallback, never a real line).
  2. The `error` listener fired for the same throw,
     with the event carrying `message` (and
     `filename`/`lineno`/`colno` per the shipped shape,
     §2.2(2)).
  3. Both fired, in registration order (handler set
     before the listener → handler first; or the
     reverse in a second fixture — one ordered check
     is enough, record which).
  4. The external-script throw also fires both (same
     assertions with `boom-2` + the external URL as
     source).
  5. A driver evaluate that throws does NOT fire
     `window.onerror` (evaluate `throw new
     Error('eval-boom')` → no new call) AND the
     automation `pageerror` still fires for it (M96
     behavior intact — assert via the driver's
     `pageerror`/`page.on('pageerror')` hook).
  6. A second inline throw after the first calls the
     handler a second time (no one-shot state).
  7. (Per the §2.2(4) finding) `return true` from the
     handler: assert the recorded behavior — if it
     suppresses nothing in Veyra, assert the
     automation `pageerror` STILL fires for the same
     throw.
- Negative control: on the unmodified tree, checks 1–4
  and 6 FAIL (handler never called); check 5 passes
  (evaluate never fired it — already the behavior);
  check 7's `pageerror` half passes. Record the exact
  failure in the eval doc.

### §4.2 Gate 2 — full parent verification suite (parent runs these)

Builds debug + release exit 0 (warnings = the 3 pre-existing
only); battery default/realtext/nodefault/stub/TND/fuzz/M11;
regressions; raw; Gate 3; modern probes 11/11 both drivers;
old probe 3/3 as-run. **Battery tallies:** if the builder adds
engine tests, the tallies move by exactly that count × 3 phases
(same discipline as M122–M127) — report the exact numbers; if
the delta differs, stop and investigate. If no engine tests
are added, tallies must match M127 exactly
(1572/1592/1572/52, cross-check 4861/47). Regressions move
147 → **149** (the two new scripts: +1 bidi glob, +1 devtools
glob) — verify the count, do not wave it through.

## §5. Risks

- **Dispatching from the wrong layer.** Hooking `eval`
  instead of the executor would fire `window.onerror`
  for driver evaluates — the exact behavior Chrome
  does not have. The negative control (check 5) is the
  tripwire; if it fails on the fixed tree, the seam is
  wrong.
- **Double dispatch.** `script_errors` recording (M96)
  and the new dispatch must not interact: one throw =
  one `error` event. A throwing `onerror` handler
  records a script error (worker precedent) — that
  recorded error must NOT itself dispatch another
  `error` event (infinite regress). The builder must
  state the guard in the eval doc.
- **The 5-arg call shape.** If the dispatch machinery
  cannot call `onerror` with 5 args without a large
  refactor, the milestone must NOT silently ship the
  listener shape (event object as the single arg) and
  call it `window.onerror` support — record the
  deviation honestly and let the parent adjudicate
  whether it is acceptable for Tier 1.
- **A handler that throws.** Worker precedent: records
  a script error, never stops the others. Same rule
  here (and per the double-dispatch risk, that recorded
  error does not re-dispatch).

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§135**, ARCHITECTURE **§3.131**.
Eval doc: `docs/WINDOW_ONERROR_EVALUATION.md` (§§0–6 builder,
§7 parent, §8 logs). Builder logs `~/workspace/m128-logs/`;
parent logs `~/workspace/m128-logs-v/`. **Builder logs live in
`m128-logs/`, NEVER in `m128-logs-v/`.** Copy ALL drivers from
`~/workspace/m127-logs-v/` and update the hardcoded `L=` in
EVERY one FIRST, then diff all of them against the previous
milestone's. The `L=` line is `L=$HOME/workspace/m128-logs` —
read the `grep ^L=` output itself before running suites
(M119/M120/M121/M122 lesson).

## §7. [PARENT — to be written by the parent agent]

## §8. [LOGS — builder fills in paths + commands]
