# M176 — timer / inline-handler / listener throws via `window.onerror` (chain item 20)

## §1 Goal and scope

M176 closes chain item 20, found as M175 finding N2: an uncaught throw
from a timer callback, an inline event handler, an `addEventListener`
listener, a `requestAnimationFrame` callback, or a `queueMicrotask`
callback is recorded as a script error but never fires the window
`error` event. Only page-script throws report (executor arms,
`executor.rs:436/482`, "page scripts only" — M128). Per HTML §8.1.4.6
"report an exception", every uncaught exception in a task, microtask,
or event handler reports at the global with a cancelable `ErrorEvent`;
M175 built that machinery (`dispatch_error_event` core, real
`ErrorEvent`, bare message) — M176 routes the remaining callback
classes into it.

Parent audit (2026-12-08): every callback invocation funnels through
`call_stored_callback` (`bindings.rs:1380`), which converts the Boa
error via `boa_error_to_js(&e, None)` — the thrown value is lost — and
every caller records the host `JsError` in `errors_staging` and
continues: tick timers and rAF (`runtime.rs` `tick`), the
`queueMicrotask` GenericJob (`bindings.rs:13012`), node dispatch
`run_phase` (`events.rs:1376`, inline handlers included — they compile
to stored callbacks, M106/M109), window dispatch `run_window_phase`
(`events.rs:822`, body inline handlers included, M119), and the
merged-walk peer (`events.rs:227/302`). Dispatch already continues
after a listener throw (record-and-continue loop) — that part is
spec-correct and must not change. Worker realms tick timers too
(`lib.rs:3119`); a worker throw records a script error and
`report_worker_errors` (`lib.rs:3764`) already surfaces it at the
window `onerror` exactly once. `HostState.worker_id`
(`runtime.rs:1572`) distinguishes worker realms.

### §1.1 IN — thrown value preserved at the callback seam

`call_stored_callback` (or a sibling variant every reporting caller
uses) returns the thrown Boa value alongside the host `JsError`
(`err.as_opaque()`, the `eval_with_thrown` pattern), so the
`ErrorEvent.error` attribute is the identical object and the message
is the bare message via M175's `exception_message`. A native engine
error with no thrown JS value reports `error === undefined`, never a
fabricated object.

### §1.2 IN — one reporting helper, all callback classes

One helper (in `events.rs`, next to `call_window_onerror`) that every
record-and-continue caller uses: record the script error exactly once
(automation `pageerror` / `exceptionDetails` unchanged — no double
recording), then report through `call_window_onerror` /
`dispatch_error_event` (real `ErrorEvent`, `cancelable: true`,
5-argument `window.onerror` call, `return true` cancels). Call sites:
tick timers (`setTimeout`/`setInterval`), tick rAF, `queueMicrotask`
job, node `run_phase` listeners (inline handlers ride this), window
`run_window_phase` listeners (body inline handlers ride this),
merged-walk peer listeners (report in the peer realm).

### §1.3 IN — worker realms keep record-only

When `worker_id` is set, the helper records only — no in-worker
`error` dispatch. The existing `report_worker_errors` propagation
surfaces the throw at the window exactly once; firing inside the
worker too would double-report. (Spec step-7.2 worker-object firing
stays OUT, M175 D2.)

### §1.4 IN — re-entrancy stays closed

A throwing `onerror` handler or `error` listener records a script
error and must not re-dispatch (the `in_error_reporting_mode` guard in
`dispatch_error_event` already owns this — pin it by gate). An
interval that throws keeps firing and reports each throw until
cleared. Dispatch continues to remaining listeners and phases after a
listener throw (existing behavior, pinned by gate).

### §1.5 OUT

- Promise job throws from `drain_jobs` (`run_jobs` bails on first
  error; the thrown-value seam differs) and
  `PromiseRejectionEvent` / `unhandledrejection` (M175 follow-up).
- Muted errors; §8.1.4.6 step-7.2 worker-object firing (M175 D2).
- Per-callback source filename tracking (D2 below).
- `DOMException`/`ErrorEvent` `toString` + `Symbol.toStringTag`
  (M175 A1, issue 109) — separate follow-up, not bundled.

## §2 Spec basis (parent's read)

HTML §8.1.4.6 (read live 2026-12-08 for M175): "report an exception"
fires `error` at the global using `ErrorEvent`, `cancelable` true,
attributes from `errorInfo`; the `onerror` handler is called with
`(message, source, lineno, colno, error)` and a `true` return cancels.
The timer task steps, the microtask checkpoint, and DOM event dispatch
all route an uncaught handler/callback exception to "report an
exception" and continue (other listeners, later tasks). M175's eval
§2 carries the verbatim IDL; no new spec surface is introduced here —
M176 is routing, not new API.

## §3 Verification targets

Standard full driver (11 phases): build (touch-forced debug + release
sha reproduction), gate, negctl vs the M175 binary, gates-prev
(M153/M163/M164/M165/M166/M167/M168/M169/M170/M171/M172/M173/M174/M175
gates + M128 + M120 + cors-fetch), battery (default / realtext /
nodefault / stub / true-nodefault with the 47-set identity / fuzz
2000 / M11 hashes), regressions, raw 17, Gate 3 23, jscompat
80/0/0 + 80/0/0 + 6/6, lib, matrix, CDP count (92/16 expected
unchanged). Probes: re-run only if the builder judges a probe-surface
change; otherwise M174 numbers stand and the eval says so. Matrix:
update the error-reporting row (or add the M176 row) in both
`TEST_CAPABILITY_MATRIX.md` and `TEST_CAPABILITY_STATE.json`, statuses
agreeing.

## §4 Gate design (builder writes the exact check list; targets below)

Twin scripts (loopback `http` fixture only, every evaluate total):
`crates/veyra-bidi/tests/client/puppeteer-timer-handler-error-bidi.mjs`
+ `crates/veyra-devtools/tests/client/playwright-timer-handler-error.mjs`.
Targets:

1. `setTimeout` throw: window `error` listener receives a real
   `ErrorEvent`, bare message, `error` is the identical thrown object,
   `cancelable === true`.
2. `setTimeout` throw: `window.onerror` 5-argument call — message,
   filename = document URL, numeric lineno/colno, identical error.
3. `onerror` returning `true` cancels (`defaultPrevented` observable
   by a later-registered error listener).
4. `setInterval` throw reports, interval keeps firing (second report),
   stops after `clearInterval`.
5. Element inline handler (`onclick` attribute) throw on dispatched
   click reports at the window.
6. Body inline handler throw reports at the window.
7. `addEventListener` listener throw reports; sibling listeners on the
   same target still run; propagation continues.
8. `requestAnimationFrame` throw reports.
9. `queueMicrotask` throw reports.
10. Non-Error throws from a timer (`throw "str"`, `throw {message}`)
    coerce the message and keep `error` identity.
11. Throwing `onerror` handler: exactly one error event, no
    re-dispatch, engine lives.
12. Throwing `error` listener: exactly one error event, no regress.
13. Worker `setTimeout` throw surfaces at the window `onerror` exactly
    once.
14. Nondiscriminating: load-time page-script throw still reports
    (M128/M175 behavior; passes on the M175 binary).
15. Nondiscriminating: a timer that does not throw fires no error
    event.
16. One `pageerror` per timer throw at the driver level (no double
    recording) — builder adjudicates discriminating vs not from the
    M175 binary's actual behavior.

Negative control vs the M175 binary: every discriminating check fails
for the right reason (no error event recorded), nondiscriminating
checks pass. Guard `instanceof ErrorEvent` with `typeof` in the
recorder (M175 N3 lesson).

## §5 Expected deviations

- **D1 — worker realms record-only.** No in-worker `error` dispatch;
  window propagation via `report_worker_errors` (M175 D2 stands).
- **D2 — `filename` is the document URL** for timer/handler throws
  (no per-callback source URL is tracked; inline-handler compile uses
  `<inline-handler>` internally but reporting follows the M128/M175
  filename rule). Lineno/colno come from Boa's parsed position where
  available, else 0.
- **D3 — promise job throws do not report** (`drain_jobs` seam);
  `queueMicrotask` host jobs do. `unhandledrejection` stays OUT.
- **D4 — sandbox realms report at their own global** (the realm the
  callback ran in); merged-walk main listeners report in the main
  realm.

## §6 Follow-ups (not this milestone)

Promise job / `unhandledrejection` reporting; muted errors;
worker-object error propagation; `toString`/`Symbol.toStringTag`
(issue 109); `reportError` filename pin (110); worker `ErrorEvent`
cancelable pin (111); per-callback source filenames.
