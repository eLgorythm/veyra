# M128 — window.onerror — Evaluation

**Milestone:** M128 — F1: `window.onerror` is never invoked for uncaught page-script errors
**Plan:** `docs/M128_PLAN.md`
**Status:** BUILDER DONE — all gates green, full battery + regressions + probes + jscompat green; awaiting parent verification (§7)
**Builder logs:** `~/workspace/m128-logs/` (drivers copied from `m127-logs-v/`, `L=` updated in all 4, diffs verified = only `L=`)

## §0. Summary

Testing #3 finding F1: a page script throwing at load (`basic-script.html` throws `boom-1`)
leaves `window.onerror` and an `error` listener on window empty, while the error IS recorded
in `script_errors` and automation `pageerror` fires (M96). This milestone hooks the
EXECUTOR page-script path and dispatches an `error` event at window with ErrorEvent
semantics: `window.onerror(message, source, lineno, colno, error)` is called with five
arguments, `error` listeners fire with an event object carrying `message`/`filename`/
`lineno`/`colno`/`error` data properties, and a `true` return from the IDL/inline
`onerror` entry cancels the (cancelable) event.

## §1. Problem and evidence

- Testing #3 (`jscompat`, diag2): `basic-script.html` throws `boom-1` at load; the
  `window.onerror` handler and the `error` listener both stayed empty; the slot works when
  called directly; automation `pageerror` fires on both paths.
- Audit (plan §1): uncaught page-script errors are RECORDED into `script_errors`
  (`runtime.rs:1447` owned vec; `record_script_error`:1491; executor classic arm relies on
  `runtime.eval` recording) but NEVER dispatched as a window `error` event, and
  `window.onerror` is never invoked. No window.onerror invocation path exists in
  `veyra-js` (only `call_worker_onerror`, `runtime.rs:2073` → `worker_bindings.rs:1315`,
  worker scope).
- The `window.onerror` slot exists as a plain `EventHandler` (M101,
  `EVENT_HANDLER_NAMES` `bindings.rs:7327+` includes `"error"`; comment verbatim:
  "`onerror` (`OnErrorEventHandler`)... get the plain `EventHandler` treatment — store +
  fire as a listener, no `ErrorEvent` semantics, no return-value suppression" — ErrorEvent
  semantics were explicitly deferred). This milestone implements them.

## §2. Design

### §2.1 What Boa carries (verified live, 2026-11-23 06:05 WIB)

Spec verified from the live HTML Standard §8.1.4.6 "report an exception" (read this day):
fire an `error` Event (cancelable=true) at the global with the `in error reporting mode`
guard (nested errors do NOT re-fire); "Returning true in an event handler cancels the
event per the event handler processing algorithm"; `ErrorEvent.error` "must initially be
initialized to undefined. Where appropriate, it is set to the object representing the
error". MDN (Window: error event) confirms `onerror` on Window is the only handler
property receiving more than one argument, and the 5-arg form applies to `onerror` only,
not `addEventListener`.

Boa findings (from cargo registry source `boa_engine-0.22.0` + live `veyra js-eval`
probes against the M127 tree):

- `JsError` has `inner: Repr` (Opaque(JsValue) | Native(JsNativeError) |
  Engine(EngineError)) + `backtrace: Option<Backtrace>` (pub(crate)); `as_opaque()`
  returns the thrown JsValue; `backtrace` is `pub(crate)` in Boa — NOT accessible from
  Veyra.
- **The plan's §2.1 premise is PARTLY WRONG, in the good direction: lineno/colno ARE
  extractable.** Boa 0.22.0 surfaces the throw position inside the error message string,
  and the M96 `parse_boa_position` pattern it cites (`" at:<line>:<col>"`) does NOT match
  the real format. Live probes (`veyra js-eval`, M127 binary):
  - `throw new Error('boom-1')` → `Error: boom-1 (js-eval:1:7)\n    at <main> (js-eval:1:7)`
  - throw inside a function → `Error: deep (js-eval:1:44)\n    at f (js-eval:1:22)\n    at <main> (js-eval:1:44)`
  - `throw 'plain-string'` → `"plain-string"\n    at <main> (js-eval:1:7)` (no position
    on the first line; the first stack frame carries it)
  - SyntaxError → `SyntaxError: expected token 'identifier', got '=' in identifier
    parsing at line 1, col 7 (native)` (position in words, no parens)
  - Boa Error objects expose `.stack` (`"    at <main> (js-eval:1:13)\n"`); native
    errors too (`null.x` → stack present, `e.name === "TypeError"`).
- **New parser `parse_boa_error_position` (veyra-js, 1-based):** (1) trailing
  `(FILE:LINE:COL)` on the first line, split from the right on `:` (handles URLs with
  ports); (2) else the first stack frame's `(FILE:LINE:COL)`; (3) else `at line L, col C`;
  (4) else `(None, None)` → lineno/colno 0. It populates `JsError.line` (finally —
  never populated before) and a new `JsError.column`, both 1-based as Boa reports them.
- **M96 finding (PROVEN live, 2026-11-23 ~06:35 WIB — not a suspicion):**
  `parse_boa_position` (`crates/veyra-devtools/src/protocol.rs:349`) searches for
  `" at:"`, which occurs in NONE of the observed Boa 0.22.0 message shapes; the M96
  gates (`cdp-exceptions.mjs`, `puppeteer-exceptions-bidi.mjs`) assert NOTHING about
  `lineNumber`/`columnNumber`. A raw-CDP probe (scratch script, deleted after use;
  log `~/workspace/m128-logs/m96-line-probe.log`) sent three throwing
  `Runtime.evaluate` calls and read `exceptionDetails`:
  `throw new Error('boom-1')` → `lineNumber:0, columnNumber:0` (description carries
  `(<devtools>:1:39)` + first frame `(<devtools>:1:16)`); multiline throw →
  `lineNumber:0, columnNumber:0` (description `(<devtools>:3:30)`, first frame
  `(<devtools>:3:7)` — again the first line is the outermost frame, the first
  frame is the throw site, confirming the parser's frame-first precedence);
  native `TypeError` (`null.x`) → `lineNumber:0, columnNumber:0`. **M96's
  `exceptionDetails` line/column are (0, 0) in practice.** NOT fixed here — out of
  scope. Follow-up: switch `parse_boa_position` to the now-populated
  `JsError.line`/`JsError.column` (this milestone populates them).

### §2.2 The four questions the plan required (answered from code)

**(1) How is the `onerror` IDL handler invoked — listener shape or 5-arg call?**
LISTENER SHAPE today, and it is the wrong shape for `window.onerror`. IDL `on*`
handlers are stored as entries in `window_listeners` (`bindings.rs:7560` removes the
ref from `window_on_handlers` + the listener list), and `run_window_phase`
(`events.rs:570`) invokes every entry via `call_stored_callback(ctx, state, ref_id,
this, &[event_obj])` — a single event-object argument. `call_stored_callback`
(`bindings.rs:1023`) takes `args: &[BoaValue]`, so a 5-arg call is possible through it.
Fix: an `error_report: Option<ErrorReport>` field on `EventState` (`bindings.rs:125`);
in `run_window_phase`'s listener loop, when it is present AND the phase is `None`
(target phase at window) AND the entry is a live window `onerror` entry
(`is_live_on_handler(state, ref_id)`, `bindings.rs:7585`, `pub(crate)` — matches the
IDL entry in `window_on_handlers` or the inline entry in `window_inline_handlers`),
call that entry with the 5 args `(message, filename, lineno, colno, error)`; all other
entries get the event object. The merged-peer walk (`run_window_phase_merged_main`)
does NOT get the special case — the error dispatch uses `dispatch_event_at_window_local`
(no merged peer), so no main-realm entry can be reached through it.

**(2) Event object shape — is there an ErrorEvent binding?**
NO `ErrorEvent` binding exists anywhere in the engine. The event object is a plain
`Event` built by `wrap_event` (`bindings.rs:1135`, `__event_proto` = Event.prototype).
Following the worker precedent (`call_worker_onerror` sets a plain `message` data
property on the event object), the dispatch sets five data properties on the event
object: `message` (string), `filename` (string — the source URL, see below),
`lineno` (1-based number), `colno` (1-based number), `error` (the thrown value, or
`undefined`). Listeners read them as `e.message` etc. A real `ErrorEvent` constructor
is a follow-up, not this milestone.

**(3) The 5th arg `error` — real object or `undefined`?**
REAL object when reachable, `undefined` otherwise — no fabrication, no retention
mechanism. The thrown value is passed synchronously from the eval site to the dispatch
in the same call stack, as a host `JsValue` through the existing `boa_to_host` /
`host_to_boa` `__veyra_refs` handle mechanism (see §5.7 for why not a raw Boa value):
- Classic arm: new sibling `BoaRuntime::eval_with_thrown` (same body as `eval`, also
  returns `boa_err.as_opaque().cloned()`). `throw new Error('boom-1')` → Opaque →
  the real Error object.
- Module arm: `run_module` (`runtime.rs:3124`) already has the rejection `reason`
  (`PromiseState::Rejected(reason)`) in scope; it now returns it alongside the
  outcome, threaded through `eval_module`/`eval_module_cached`.
- Native engine errors (`null.x` → `TypeError`, Repr::Native): `as_opaque()` is
  `None` — there IS no thrown JS object, so the 5th arg is `undefined`. Materializing
  a same-name Error object would be fabrication per the plan; recorded as a follow-up.
- Oversize-skipped scripts and `invoke_if_callable` (preload) errors: no dispatch
  (see §2.3).
- Module lineno/colno: `reason.to_string()` carries no position, so `run_module`
  parses it from `reason.stack` (best effort, via the same parser) and sets it on the
  `JsError` it returns; a primitive reason has no stack → `(0, 0)`.

**(4) Return-`true` suppression — what does it suppress in Veyra today?**
NOTHING. No default error logging exists in Veyra; M101's comment is exact. So
return-`true` suppresses nothing else — but it MUST set `event_state.default_prevented
= true` (the event is cancelable=true per spec §8.1.4.6), observable by a later
listener reading `e.defaultPrevented` and by `dispatch_event_at_window_local`
returning `false` (`finish`, `events.rs:546`). It must NOT suppress M96
`pageerror`/`exceptionDetails`: those are driven by `script_errors` recording, which
happens in `eval`/`record_script_error` BEFORE and INDEPENDENT of the dispatch. A
listener calling `e.preventDefault()` also sets `default_prevented` (existing
mechanism) — spec-consistent, and the gate asserts it.

### §2.3 Seam and scope decisions

- **Seam:** the executor's `run_scripts` (`executor.rs:319`) + a new `report_errors:
  bool` parameter — page scripts `true`, init (preload) scripts `false`, executor
  tests `false` except the new engine test. Init scripts default NOT dispatched per
  the plan (Chrome's behavior for preload-style scripts was not proven, and the seam
  is the same if revisited).
- **Dispatch site:** new `BoaRuntime::report_window_error(&mut self, err: &JsError,
  thrown: Option<JsValue>)` (`runtime.rs`, next to `call_worker_onerror`, same
  delegate shape) → new `call_window_onerror` (`events.rs`, next to
  `dispatch_event_at_window_local`): builds cancelable=true `EventState("error")`
  (`EventState::new("error", false, true, false)` — note the worker precedent passes
  cancelable=false; the window error event is cancelable per spec), sets the five
  data properties, calls `sync_body_window_handler(ctx, state, "error")` FIRST
  (so a `<body onerror="...">` inline handler — `"error"` IS in `WINDOW_REFLECTING`,
  `events.rs:55` — is compiled into the window slot before the snapshot), then
  dispatches via `dispatch_event_at_window_local`. `dispatch_event_at_window`
  (`events.rs:478`) is NOT used: it adds the merged-peer walk, which would fire the
  main realm's `onerror` for a sandbox error. `_local` runs only the current runtime's
  window listeners — correct for both main and sandbox.
- **`in error reporting mode` guard:** new bool on `HostState` (`runtime.rs` ~1300),
  checked+set inside `call_window_onerror`, cleared afterwards (a `true` return from
  the handler, a throwing handler, or a second error during the dispatch must all
  clear it — set-then-clear around the dispatch, not set-then-forget). While set,
  errors recorded do NOT re-dispatch — this is the spec's own answer to infinite
  regress; a throwing `onerror` handler records a script error (worker precedent:
  `run_window_phase` pushes handler throws to `errors_staging`) and never stops the
  other listeners.
- **Source URL:** mirror of M96's `exception_url` (`protocol.rs:374`): the script's
  own URL when `JsError.filename` names a real one (external script/module), else
  the document URL. `"<devtools>"` and `"script:N"` (inline scripts) are not URLs —
  they fall back and never leak into the event.
- **What dispatches:** classic inline + external page-script throws (Tier 1) and
  module-script throws (same seam — the module arm carries the real reason object
  and a best-effort position from `reason.stack`). Oversize-skipped scripts do NOT
  dispatch (nothing ran; analogous to a load failure, which fires on the script
  element, not `window.onerror`). Timer/inline-handler throws: NOT covered — they do
  not go through `run_scripts` (timers via `drain_jobs`; handlers via
  `call_stored_callback` → `errors_staging` in `events.rs`) — follow-up. Sandbox
  realms: per-runtime hook covers both; the error event fires at that realm's window
  (init scripts in sandboxes are not dispatched — `report_errors=false` — so no
  sandbox dispatch happens in Tier 1; the mechanism is realm-correct if enabled).
- **Driver evaluates do NOT dispatch:** `runtime.eval` (the driver path) never calls
  `report_window_error` — only the executor's page-script arms do. Gate check 5 is
  the tripwire.

## §3. Implementation

All in `crates/veyra-js` except the three engine call sites.

**`runtime.rs` — error position + thrown value plumbing:**
- `JsError` gains `column: Option<u32>` (1-based, like `line`); the M7 comment
  claiming the `(unknown at:LINE:COL)` shape is corrected — that shape does not
  exist in Boa 0.22.0.
- New `parse_boa_error_position(message) -> (Option<u32>, Option<u32>)`
  (1-based, frame-first precedence — see §2.1); `boa_error_to_js` populates
  `line`/`column` from it, so `JsError.line` is finally populated.
- New `BoaRuntime::eval_with_thrown` — same body as `eval`, also returning
  the thrown value as a host `JsValue` (`err.as_opaque().cloned().map(|v|
  self.boa_to_host(v))`): an object becomes an opaque `Object` id via the
  EXISTING `boa_to_host` `__veyra_refs` handle mechanism (the same one
  every driver evaluate uses — not a new retention mechanism).
  `eval` delegates to it. No-js stub: `(self.eval(..), None)`.
- New `BoaRuntime::report_window_error(&mut self, err: &JsError, thrown:
  Option<JsValue>)` — resolves a host `Object` id synchronously via
  `host_to_boa` (a stale id degrades to `undefined`), passes the Boa
  value to `events::call_window_onerror`, then `drain_staging()` (mirrors
  `call_worker_onerror`). No-js stub: no-op.
- `run_module` now returns `(Result<(), JsError>, Option<JsValue>)` — the
  rejection reason as a host value (same `boa_to_host` handle) — and
  parses the position from `reason.stack` (best effort; `JsValue` has no
  property access in Boa 0.22, so it goes through
  `reason.as_object()`); `eval_module` / `eval_module_cached` thread the
  tuple through (their no-js stubs return `(Err(..), None)`).
  `eval_module_exports` destructures (`.0?`). 23 runtime-test call sites
  updated (`.0.unwrap()` / `.0.unwrap_err()`); `test262_modules.rs:290`
  matches on `.0`. `js_fuzz.rs:297` (`let _ =`) needed no change.
- `HostState` gains `in_error_reporting_mode: bool` (init `false`).

**`bindings.rs` — the report carrier:**
- New `ErrorReport { message, filename, lineno, colno, error: BoaValue }`
  (`pub(crate)`); `EventState` gains `error_report: Option<ErrorReport>`
  (init `None` in the single construction point `EventState::new`).

**`events.rs` — dispatch:**
- `run_window_phase`: when `error_report` is present AND the phase is `None`
  AND the entry is a live window `onerror` entry (`is_live_on_handler`),
  the entry is called with the 5 args; a return with `as_boolean() ==
  Some(true)` sets `default_prevented = true`. All other entries get the
  event object. The merged-peer walk gets no special case (the error
  dispatch never has a merged peer).
- New `call_window_onerror(ctx, state, err, thrown)`: `in_error_reporting_mode`
  guard (set, dispatch, clear); source via the `exception_url` mirror
  (real URL else document URL); cancelable `EventState("error")`; five data
  properties on the event object; `sync_body_window_handler(ctx, state,
  "error")` first; dispatch via `dispatch_event_at_window_local`.

**`executor.rs` — the seam:**
- `run_scripts(runtime, scripts, report_errors: bool)`. Classic arm uses
  `eval_with_thrown`; module arm destructures the `(result, thrown)` tuple;
  both dispatch on `Err` only when `report_errors`. Oversize-skipped scripts
  and `invoke_if_callable` errors do NOT dispatch.
- New engine test `run_scripts_throwing_script_reports_window_onerror`
  (9 executor tests total): handler + listener fire in registration order,
  message contains `kaboom`, lineno 1, colno > 0, 5th arg `instanceof Error`,
  `script_errors` still exactly 1, later script ran. The harness document
  has no URL, so the test asserts source `""` — the driver gates assert the
  real URL. The 7 pre-existing executor test call sites pass `false`.

**`crates/veyra-engine-api/src/lib.rs` — call sites:** sandbox init `:2578`
  → `false`, main init `:2592` → `false`, page scripts `:2607` → `true`
  (with a comment).

## §4. Gates

`crates/veyra-bidi/tests/client/puppeteer-window-onerror-bidi.mjs` +
`crates/veyra-devtools/tests/client/playwright-window-onerror.mjs` (both in
the regressions globs), loopback fixture only, 7 checks each:
1. handler called with message/source (page URL), lineno 1, colno > 0, 5th
   arg a real `Error` (`errName === "Error"`);
2. listener fires with the same values on the event object
   (`prevented === false`);
3. registration order — handler before listener per throw, throws in
   document order (boom-1, boom-2, boom-ext); later scripts still ran
   (`__after1`, `__afterExt`);
4. external-script throw — source is the script's own URL (`…/app.js`);
5. driver evaluate does NOT fire `window.onerror` AND automation `pageerror`
   still fires;
6. second throw calls the handler again (reload re-arms; 3 handler calls);
7. return-`true` cancels — later listener reads `defaultPrevented === true`.
**Results (own runs, debug binary): BiDi 7/7, CDP 7/7** (logs
`~/workspace/m128-logs/gate-bidi.log`, `gate-cdp.log`).
**Negative control (REQUIRED, both drivers):** with the page-scripts call
site flipped to `report_errors=false` and the debug binary rebuilt,
**1/7 both** — checks 1, 2, 3, 4, 6, 7 FAIL with `__calls === []` (handler
never called; the page still loaded, `__after1`/`__afterExt` true), check 5
PASSES. Logs `gate-bidi-negctl.log`, `gate-cdp-negctl.log`. The flag was
restored to `true`, the binary rebuilt, and the BiDi gate re-run: **7/7**
again (`gate-bidi-restore.log`).

## §5. Deviations

1. **Plan §2.1 overturned (in the good direction): lineno/colno ARE
   extractable.** The plan said "`JsError` has only message/filename/line —
   NO column" and the honest default was `lineno = line.unwrap_or(0)`,
   `colno = 0 always`, pending a check of whether Boa exposes a location.
   The check (live `veyra js-eval` probes + Boa 0.22.0 source) says YES —
   via the message string, frame-first. `JsError` now carries `line` AND a
   new `column` (both 1-based), populated by `boa_error_to_js`; the
   dispatch uses them with a 0 fallback only when Boa reports nothing.
2. **Plan §2.2(3) resolved toward the real object on BOTH arms.** The 5th
   arg is the real thrown object for classic throws (`as_opaque()`) AND
   module throws (the rejection reason threaded through `run_module` /
   `eval_module` / `eval_module_cached`) — not just classic. Native engine
   errors (`TypeError` from `null.x`) still get `undefined`: no thrown JS
   object exists for Repr::Native, and fabricating one is forbidden by the
   plan.
3. **Module position comes from `reason.stack`, not the message.**
   `reason.to_string()` carries no position, so `run_module` parses it
   from the reason's `.stack` property (best effort; a primitive reason has
   no stack → `(0, 0)`). The plan did not pin this; it is the only
   position source for the module arm.
4. **The plan's M96 premise is wrong (proven, §2.1).**
   `parse_boa_position` does NOT parse a real Boa shape — `" at:"` occurs
   in no observed Boa 0.22.0 message, and live raw-CDP probes prove M96's
   `exceptionDetails` line/column are `(0, 0)` in practice. NOT fixed here
   (out of scope); the fix shape (use the now-populated `JsError.line` /
   `column`) is a follow-up.
5. **Negative control: check 7 fails too.** The plan required 1–4 + 6 to
   fail and 5 to pass; actual is 1, 2, 3, 4, 6, 7 fail (all with
   `__calls === []`) and 5 passes — 7 fails as the expected consequence of
   the handler never running.
6. **Engine test: the plan's "only if trivial" condition was met**, so one
   engine test exists (`run_scripts_throwing_script_reports_window_onerror`).
   Battery tallies therefore move +1 in each of the default / realtext /
   nodefault phases (expected 1573/1593/1573/52, cross-check 4864/47).
7. **The thrown value travels as a host `JsValue`, not a live Boa value.**
   The first implementation returned `Option<BoaValue>` from
   `eval_with_thrown` / `run_module` / `eval_module*` — the battery's
   stub + true-nodefault phases then FAILED TO COMPILE (M126 lesson,
   repeated): `boa_engine` is an optional dependency, so `BoaValue`
   does not exist in the no-js build, and the executor (compiled in
   both builds) needs feature-agnostic signatures. The fix routes the
   value through the EXISTING `boa_to_host` / `host_to_boa`
   `__veyra_refs` handle mechanism: the object id is created
   synchronously at the throw site and resolved synchronously by
   `report_window_error` in the same call stack; a stale id degrades
   to `undefined`. No new retention mechanism. No-js stubs added for
   `eval_with_thrown` and `report_window_error` (the M126 class of
   bug — a js-only method with no stub). The first battery run's
   default/realtext/nodefault tallies (1573/1593/1573, all clean) were
   DISCARDED as invalid because the run as a whole failed to compile;
   the full battery was re-run from scratch after the fix (see §8).

## §6. Follow-ups

- Real `ErrorEvent` constructor (listeners currently get a plain `Event` with data
  properties; `e instanceof ErrorEvent` is false).
- Materialize native engine errors (`TypeError` etc.) as same-name `Error` objects
  for the 5th arg (today `undefined` — no thrown JS object exists for Repr::Native).
- Module-throw lineno/colno when the reason has no `.stack` (primitive reasons).
- Timer / inline-handler throws through the same reporting path (not via
  `run_scripts` today).
- Init (preload) script errors: dispatch or not (needs a Chrome-behavior proof).
- M96 follow-up: switch `parse_boa_position` (`protocol.rs:349`) to the now-populated
  `JsError.line`/`JsError.column` — the `" at:"` pattern matches no observed Boa
  0.22.0 message (§2.1).
- `location.hash` setter, `location.assign`/`replace`/`reload` — unrelated, carried
  from M125.

## §7 Parent verification

Parent-verified 2026-11-23 08:11–08:50 WIB. Verdict: **DONE —
F1 is closed on both paths; the JS-compat suite is 72/0/8
with zero failures for the first time since Testing #3.**
Every parent tally matches the builder's; the two
plan premises the builder overturned were both
re-verified live by the parent, not taken on trust.

### §7.1 Adjudication 1 — lineno/colno ARE extractable (plan §2.1 overturned, correctly)

The parent re-probed Boa 0.22.0 live with the M127 binary
(`veyra js-eval`, own runs):
- `throw new Error('boom-1')` →
  `Error: boom-1 (js-eval:1:7)` + `at <main> (js-eval:1:7)`.
- Nested `function f(){ throw new Error('deep'); } f();` →
  `Error: deep (js-eval:1:43)` + `at f (js-eval:1:21)` +
  `at <main> (js-eval:1:43)`. The first line's position
  (1:43) is the OUTERMOST frame (the `f()` call site);
  the first frame (1:21) is the throw site. (The
  builder's §2.1 quotes 1:44/1:22 — a one-character
  difference in their probe string; the shape is
  identical.)
- `null.x` → `TypeError: cannot convert 'null' or
  'undefined' to object (js-eval:1:6)` + frame.
- `throw 'plain-string'` → `"plain-string"` with NO
  position on the first line, first frame
  `at <main> (js-eval:1:7)`.

Frame-first precedence is therefore correct, and the
code implements it (`parse_boa_error_position`,
`runtime.rs:1494`: first `at ` frame, else first-line
trailing position, else `at line L, col C`, else
`(None, None)`). **Doc nit:** the eval doc's §2.1
numbered list says (1) trailing first-line position,
(2) first stack frame — swapped relative to the code.
The CODE is frame-first (and the code's own doc
comment at `runtime.rs:1471` states it correctly, as
does the §2.1 M96 paragraph). The list is the slip;
the implementation is right. `JsError.column` is new
(`runtime.rs:143`); `boa_error_to_js` populates
`line`/`column` at :1544–1547. The M7 comment claiming
the `(unknown at:LINE:COL)` shape is corrected in the
code — that shape does not exist in Boa 0.22.0.

### §7.2 Adjudication 2 — M96's `exceptionDetails` line/column are (0, 0) in practice (PROVEN, not suspected)

The parent read the builder's raw-CDP probe log
(`~/workspace/m128-logs/m96-line-probe.log`) in full:
all three throws report `lineNumber:0,
columnNumber:0` — while their descriptions carry the
position (`(<devtools>:1:39)` first line,
`(<devtools>:1:16)` first frame; multiline
`(<devtools>:3:30)` / `(<devtools>:3:7)`; native
`(<devtools>:1:20)` / `(<devtools>:1:15)`). The
descriptions confirm the frame-first story a third
time. The builder's §2.1 claim stands: `parse_boa_position`
(`protocol.rs:349`) searches for `" at:"`, which occurs
in none of the observed Boa 0.22.0 message shapes, and
the M96 gates assert nothing about `lineNumber` /
`columnNumber`. NOT fixed here (out of scope, recorded
as a follow-up: switch it to the now-populated
`JsError.line` / `column`). The parent notes this is a
real, live M96 gap — not a hypothetical — and it is
the next thing to fix in that area.

### §7.3 Code reads (parent, own reads)

- `call_window_onerror` (`events.rs:582`): guard
  set/clear around the dispatch (set at :591, cleared
  at :637 — set-then-clear, not set-then-forget);
  source URL mirror (real URL else document URL;
  `"<devtools>"`/`"script:N"` fall back, never leak);
  `lineno`/`colno` from `err.line`/`column` with 0
  fallback; five data properties on the event object;
  `sync_body_window_handler(ctx, state, "error")` first;
  dispatch via `dispatch_event_at_window_local`
  (NOT `dispatch_event_at_window` — no merged-peer
  walk, so a sandbox error cannot fire the main realm's
  `onerror`); cancelable=true.
- `run_window_phase` special case (`events.rs:715`):
  the 5-arg call happens only when the phase is `None`
  (target) AND `error_report` is present AND the entry
  is a live window `onerror` entry
  (`is_live_on_handler`); every other entry gets the
  event object; a `true` return sets
  `default_prevented`; a throwing handler is pushed to
  `errors_staging` (recorded, never stops the others).
- `ErrorReport` (`bindings.rs:244`), `EventState.error_report`
  (:191, init `None` :286).
- `report_window_error` (`runtime.rs:2190`),
  `eval_with_thrown` (:2221), no-js stubs (:4411/:4422);
  `in_error_reporting_mode` (:1352, init `false` :1424).
- Executor seam (`executor.rs:330` param; dispatch
  sites :404 classic, :436 module — read in context,
  both `Err`-only and `report_errors`-gated).
- Engine call sites (`lib.rs`): sandbox init :2578
  `false`, main init :2592 `false`, page scripts :2607
  `true`. ✓
- The 5th-arg plumbing: classic via `as_opaque()`
  through the existing `boa_to_host`/`host_to_boa`
  `__veyra_refs` handle (no new retention mechanism);
  module via the rejection reason threaded through
  `run_module`/`eval_module`/`eval_module_cached`
  (position parsed from `reason.stack`, best effort).
  Native engine errors → `undefined` (no thrown JS
  object exists for Repr::Native — no fabrication).
  The builder's §5.7 incident (first battery
  DISCARDED — `Option<BoaValue>` doesn't exist in the
  no-js build, stub+TND failed to compile) is the
  M126-class bug recurring; the fix (host `JsValue`
  handle + no-js stubs) and the full re-run from
  scratch are the correct response, and the parent's
  own battery below is a clean from-scratch run on the
  fixed tree.

### §7.4 Builds (parent, own runs)

- Debug + release: exit 0, exactly the 3 pre-existing
  warnings (`grep -c "^warning"` = 4 including the
  summary line). Logs `build-debug.log`,
  `build-release.log`.

### §7.5 Gates (parent, own runs, fixed tree)

- `puppeteer-window-onerror-bidi.mjs`: **7/7, exit 0**.
  Log `gate-bidi.log`.
- `playwright-window-onerror.mjs`: **7/7, exit 0**.
  Log `gate-cdp.log`.
- Gate script read by the parent: the 7 checks match
  plan §4.1 (handler 5-arg with `lineno === 1`,
  `colno > 0`, real `Error`; listener event props;
  exact registration-order string over boom-1/boom-2/
  boom-ext; external source = `…/app.js`; driver
  evaluate tripwire WITH automation `pageerror`
  still firing; reload re-arm; return-`true`
  cancellation). The fixture throw is on line 1 of
  its inline script, so `lineno === 1` is a real
  assertion, not a tautology.
- Engine test (parent ran it with the CORRECT target
  — `--lib`, not `--test executor`, which does not
  exist; the parent's first attempt hit
  `no test target named 'executor'`, operator error):
  `executor::tests::run_scripts_throwing_script_reports_window_onerror`
  **ok, executor 9/9**. Log `test-executor.log`.

### §7.6 Battery (parent, own runs)

- Default: **1573 passed / 0 failed**.
- Realtext: **1593 passed / 0 failed**.
- Nodefault: **1573 passed / 0 failed**.
- Stub: **52/0**.
- True-nodefault: **73 passed / 47 failed, exit 101
  (expected)** — the failure names are byte-identical
  to M127 (47/47, no diff either way).
- Fuzz: **2000/2000 iterations, 0 panics**, slowest
  12,973 µs (#0).
- M11: **✓✓** (both hash tests 1/1).
- Cross-check: **4864/47** — exactly M127 + 3 (one new
  engine test × 3 phases), as predicted.
- Logs `battery-{default,realtext,nodefault,stub,
  true-nodefault}.log`, `fuzz.log`,
  `battery-m11-{style,geometry}.log`,
  `battery-progress.txt`.

### §7.7 Regressions / raw / Gate 3 (parent, own runs)

- Regressions: **149/149, 0 failed** (M127 147 + the 2
  new window-onerror gates). Exit 0. Log
  `regressions-out.log`.
- Raw: **14/14**, exit 0. Log `raw-out.log`.
- Gate 3: **23/23**, exit 0. Log `gate3-out.log`.

### §7.8 Probes (parent, own runs)

- Modern probe, BiDi: **11/11** (`firstFailure: null` ×
  11), exit 0. Log `probe-bidi.log`.
- Modern probe, CDP: **11/11**, exit 0. Log `probe-cdp.log`.
- Old probe (example / HN / Wikipedia): **3/3 as-run**,
  exit 0. Log `probe-old.log`. Wikipedia leg: goto
  9,550 ms, innerText 109,512, textContent 146,808
  (builder: 9,262 ms / 146,802 — +288 ms / +6 chars
  of live-site drift, same baseline).

### §7.9 JS-compat cross-check (parent, own runs)

- BiDi `jscompat-bidi.mjs`: **72 passed / 0 failed / 8
  deferred**, exit 0. Log `jscompat-bidi.log`.
- CDP `jscompat-cdp.mjs`: **72 passed / 0 failed / 8
  deferred**, identical, exit 0. Log
  `jscompat-cdp.log`.
- **F1 is closed. The JS-compat suite has zero
  failures for the first time since Testing #3.**
  (Parent note: the first BiDi run in this
  verification failed with `MODULE_NOT_FOUND` because
  the parent ran it from the devtools client dir
  instead of the bidi client dir — the same operator
  slip as M127 §7.9, not an engine result; re-run
  from the correct dir gave the 72/0/8 above.)
- The 8 DEFERRED are unchanged: classList, outerHTML,
  XMLSerializer, firstElementChild, import.meta.resolve,
  import maps, cross-origin modules,
  navigator.userAgent/platform. Two of them (outerHTML,
  XMLSerializer) are M129 — the next milestone.

### §7.10 Risks and follow-ups

- **The position parser reads Boa's message string.**
  It is best-effort by construction (frame-first,
  then first line, then `at line L, col C`, else
  `(0, 0)`). If Boa changes its message format in a
  future upgrade, lineno/colno degrade to 0 — the
  dispatch still fires, the handler still gets the
  message + source + error object. No gate pins a
  Boa-internal format; the gates pin the observed
  positions (line 1, col > 0) on the current Boa.
- **Native engine errors get `error === undefined`.**
  Recorded as a follow-up (materialize a same-name
  `Error` object). Not a defect for Tier 1: the
  handler still fires with message/source/lineno/colno.
- **Module throws with a primitive reason get
  `(0, 0)`.** Same class as above — best-effort,
  recorded.
- **No `ErrorEvent` constructor.** Listeners get a
  plain `Event` with five data properties;
  `e instanceof ErrorEvent` is false. Follow-up.
- **Timer / inline-handler throws** are not covered
  (not via `run_scripts`). Follow-up.
- **M96 `exceptionDetails` line/column (0, 0)** is
  now a proven live gap (§7.2) — the follow-up is to
  switch `parse_boa_position` to the now-populated
  `JsError.line` / `column`.
- Nothing else in this milestone needs a follow-up.
  The next milestone in the chain is M129
  (`page.content()`).

## §8. Logs

- Builder logs: `~/workspace/m128-logs/` (builds, gates, battery, regressions,
  raw, gate3, probes, jscompat).
- `veyra js-eval` probes (2026-11-23 06:05–06:10 WIB, M127 binary): `throw new
  Error('boom-1')` → `Error: boom-1 (js-eval:1:7)` + `at <main> (js-eval:1:7)`;
  function-nested throw; string throw; SyntaxError `at line 1, col 7`; `.stack`
  present on thrown and native errors. No separate log file — outputs quoted verbatim
  in §2.1 above.
- Live CDP check of M96 `exceptionDetails` lineNumber
  (`m96-line-probe.log`, raw CDP over node's built-in WebSocket; the first
  attempt via `ctx.newCDPSession` failed — `Target.attachToBrowserTarget` is
  not implemented in Veyra, a carried follow-up; the second attempt via
  `/json/list` + raw WS worked): all three throws report
  `lineNumber:0, columnNumber:0` — the M96 finding in §2.1 is PROVEN, not
  suspected. Probe script deleted after use.
- **Final tallies (all own runs, after the §5.7 stub fix + full re-runs):**
  builds debug + release exit 0, 3 pre-existing warnings each
  (`build-debug2.log`, `build-release2.log`); engine test
  `run_scripts_throwing_script_reports_window_onerror` passes, executor 9/9
  (`test-executor2.log`); gates BiDi 7/7 (`gate-bidi2.log`), CDP 7/7
  (`gate-cdp2.log`); negative control 1/7 both (`gate-bidi-negctl.log`,
  `gate-cdp-negctl.log`); battery **1573/1593/1573/52** (all clean as-run),
  TND **73/47** (failure names byte-identical to M127), fuzz **2000/2000**
  (0 panics, slowest 15,928 µs #0), M11 **✓✓**, cross-check **4864/47**;
  regressions **149/149** (`regressions.log`); raw **14/14** (`raw.log`);
  Gate 3 **23/23** (`gate3.log`); probes **11/11 both** (`probe-bidi.log`,
  `probe-cdp.log` — the first probe attempt was killed by a VM restart
  mid-BiDi-probe at 6/11 and re-run from scratch); old probe **3/3**
  (`probe-old.log`: Wikipedia goto 9,262 ms, innerText 109,512,
  textContent 146,802 — +14 vs the 146,788 baseline, live-site drift);
  jscompat **72/0/8 both paths** (`jscompat-bidi.log`, `jscompat-cdp.log`,
  exit 0 — F1 closed).
- **Discarded runs (do not tally):** the first full battery run
  (1573/1593/1573 as-run in the js phases) is INVALID — its stub +
  true-nodefault phases failed to COMPILE (§5.7); the battery was re-run
  from scratch after the fix (logs overwritten: the old per-phase logs
  were deleted before the re-run).
