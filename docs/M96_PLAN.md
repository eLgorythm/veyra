# M96 — Exception surfacing (`script_errors()` → BiDi/CDP) — PLAN

Parent audit, 2026-11-19 ~20:05 WIB (read-only prep while the M95
parent battery runs; builder spawns only after the M95 wrap-up).
El: "Selesaikan semua" — the three named M94 follow-ups, in order:
M95 `Element.style`, M96 this milestone, M97 Puppeteer pin upgrade.
M79 stays parked, Bab IV stays excluded.

## §0 — Audit findings (verified against the repo, not assumed)

- **The gap (M89 H2, proven):** a script-eval throw is recorded
  ONLY in `Engine::script_errors()` and never reaches either
  driver. Until this milestone exists, every script-eval throw
  is silent to both drivers.
- **The source exists.** `Engine::script_errors()`
  (`veyra-engine-api/src/lib.rs:2059`) returns the ACTIVE tab's
  runtime errors, or `js_setup_errors` when no runtime exists.
  `JsError { message: String, filename: Option<String>, line:
  Option<u32> }` (`veyra-js/src/runtime.rs:128`) — NO column,
  NO stack. The position lives inside the message string only
  (e.g. `(unknown at:1:7)`); M7 never parsed it out.
  `release_document` (runtime.rs:1429) clears BOTH
  `console_logs` and `script_errors` on navigation — the vec is
  per-document.
- **The pattern to mirror exists (console).** The actor records
  `before = engine.console_logs().len()` before a command and
  diffs after via `console_new(engine, before)`
  (`veyra-devtools/src/actor.rs:1536`). There are exactly
  THREE `before` sites (:2733, :2834, :2913) with matching diffs
  (:2792, :2845, :2925). Command results carry `console_new:
  Vec<ConsoleEntry>` (:235, :252). Servers emit CDP
  `Runtime.consoleAPICalled` (server.rs:1314) and BiDi
  `log.entryAdded` with `type: "console"`
  (`veyra-bidi/src/dispatch.rs:1007-1052`, gated by
  subscription, `source: {realm, context}`,
  `timestamp: epoch_ms()`).
- **The BiDi exception shape exists for RESULTS.**
  `js_error_to_exception_details` (dispatch.rs:877) maps a
  thrown `JsError` to `exceptionDetails` for `script.evaluate`
  / `callFunction` (already shipped; test at :4603). It parses
  Boa's position with `parse_boa_position` (:905): 0-based
  `(line, col)`, `(0, 0)` when unparseable — never fabricated.
  Note: the BiDi RESULT shape has NO honest field for the
  message itself (recorded in BIDI_EVALUATION.md §8). The LOG
  entry below is where the message finally becomes
  driver-visible.
- **CDP has NO `Runtime.exceptionThrown` emission today.**
  Only a comment at server.rs:3652 noting Chrome reports a
  `runImmediately` throw via it. The CDP Runtime domain has 7
  commands; the emit site to mirror is server.rs:1314
  (`consoleAPICalled`).

## §1 — Scope: what ships

Mirror the console diff-by-count pattern for script errors.
No new channel, no new `TargetEvent` variant (console uses
neither — it rides the per-command result).

- At EACH of the three `before` sites in actor.rs, also
  record `errors_before = engine.script_errors().len()`,
  and carry `script_errors_new: Vec<JsError>` on the command
  result next to `console_new`. The builder enumerates the
  three sites by command and records them in the eval; if
  any command path that can run JS (navigate, evaluate,
  addInitScript `runImmediately`, reload, traversal) does NOT
  go through one of the three sites, wire the diff there too
  and say so in the eval. The load-time case (M89) MUST be
  covered: a throw during bundle evaluation on `Page.navigate`
  surfaces when the goto command returns.
- **BiDi:** for each new error, emit `log.entryAdded` with
  `type: "exception"`, `level: "error"`, `text: <message>`,
  `source: {realm, context}` (same realm/context as the
  console mapping), `timestamp: epoch_ms()`. Gated by the
  same subscription check as the console mapping. NO
  `stackTrace` — Veyra captures none; never invent one.
  NO `exceptionDetails` on the log entry (that shape belongs
  to `script.evaluate` results, already shipped).
- **CDP:** for each new error, emit `Runtime.exceptionThrown`
  with `exceptionDetails`: `exceptionId` (a per-target
  monotonically increasing id starting at 1 — Chrome mints
  ids; record the choice), `text: "Uncaught"`,
  `lineNumber`/`columnNumber` from `parse_boa_position`'s
  logic (0-based; `(0, 0)` when unparseable — reuse it, do
  not write a second parser; verify whether `JsError.line`
  or the message parse is authoritative and record it),
  `url` from `JsError.filename` when present (else the
  command's URL, same rule as the BiDi result mapping at
  dispatch.rs:983), `exception: {type: "object", subtype:
  "error", description: <message>}`. `timestamp`: match the
  unit Veyra already uses for its other Runtime timestamps
  (find the precedent in-tree; do not guess the unit).
  Emit only to sessions with `Runtime` enabled (same gating
  rule as `consoleAPICalled`).
- **Deduplication is structural:** the diff-by-count only
  reports errors since the last command, so each error is
  emitted exactly once. The gates assert this (two
  consecutive commands, second one sees nothing new).
- `js_setup_errors` (no runtime) are included in the diff —
  they are part of `script_errors()`.

## §2 — Gates

**Gate 1 — the surfacing gate.**

- New gate scripts (they JOIN the regression glob — suite
  93 → 95): `cdp-exceptions.mjs` +
  `puppeteer-exceptions-bidi.mjs`. Fixture: local server on
  127.0.0.1, no live sites. Cases, at minimum:
  (a) a bundle-eval throw at load (a script that throws
  `TypeError` during evaluation — the M89 shape, now
  visible); (b) a `Runtime.evaluate` throw (the error must
  appear BOTH as the evaluate result's `exceptionDetails`
  AND as one `exceptionThrown`/`log.entryAdded` event);
  (c) a timer throw (`setTimeout` throwing — surfaces on a
  later command's drain); (d) `Page.addScriptToEvaluateOnNewDocument`
  with `runImmediately: true` and a throwing source;
  (e) a no-throw control page (zero exception events);
  (f) the dedup assertion (a second command after (a)–(d)
  sees no repeat).
  For BiDi: assert the `log.entryAdded` event arrives with
  `type: "exception"`, `level: "error"`, and the message as
  `text`. For CDP: assert `Runtime.exceptionThrown` arrives
  with `exceptionDetails.text === "Uncaught"` and the
  message in `exception.description`.
- New engine tests (file of the builder's choice): the diff
  helper returns exactly the new errors; `script_errors()`
  is per-document (cleared on navigation); the evaluate
  result mapping is untouched.
- Re-run the M89 diag scripts as a NON-gate sanity check:
  with M95's fix the TodoMVC bundle no longer throws, so
  H2's verdict is unchanged in the diag's own terms — record
  that, do not touch the diag scripts.

**Gate 2 — battery.** Standard `run-battery.sh`. Anchors:
the M95 PARENT verification tallies (to be filled by the
parent at spawn time — do NOT use the builder's M95
numbers as anchors). Expected deltas: only the new unit /
  engine tests, accounted for by name in the eval.

**Gate 3 — regressions/raw/gate3/probes.** Standard
drivers. Anchors: the M95 parent tallies (fill at spawn).
Suite grows 93 → **95** (two new scripts).

## §3 — Non-goals (do NOT build)

- Stack traces (Veyra doesn't capture them — a
  stack-capture milestone would be separate; never fake
  one).
- Any change to `script.evaluate` / `callFunction`
  `exceptionDetails` (already shipped), to
  `Runtime.consoleAPICalled`, or to the console diff.
- Playwright `pageerror` synthesis beyond the protocol
  events (Playwright derives it from
  `Runtime.exceptionThrown` — it comes free).
- The H1 React concurrent-render stall (separate
  investigation milestone, not M96).
- Any change to the diag scripts or their verdict logic.

## §4 — Risks / notes for the builder

- The navigate path is the one that matters most (M89's
  case) and the easiest to get wrong: verify the throw is
  in the vec BEFORE the navigate command's diff runs, and
  that `release_document`'s clear happens at navigation
  START (so the load's own errors survive into the diff).
  If the clear runs after the load, the diff is empty and
  the gate will catch it — that is what Gate 1(a) is for.
- A timer throw is only observed when a later command
  drains it. If no command ever follows, the error sits in
  `script_errors()` until the next command — that is the
  honest synchronous-engine behaviour (same as console);
  record it, do not build a background pusher.
- `JsError.line` vs the message parse: check which one
  `js_error_to_exception_details` trusts and why, and use
  the same one on the CDP side. If they disagree for some
  error class, record it in the eval.
- Logs: `~/workspace/m95-logs/` is M95's; M96 uses
  `~/workspace/m96-logs/` (builder), parent verifies in
  `~/workspace/m96-logs-v/`. Eval:
  `docs/EXCEPTION_SURFACING_EVALUATION.md` (§§0–6 builder,
  §7 parent).
