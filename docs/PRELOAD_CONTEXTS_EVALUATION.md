# `script.addPreloadScript` `contexts` scoping + BiDi evaluate-then-call — Evaluation (M108)

## §0. What shipped

M108 closes the M96 §2.8 limitation: Puppeteer's
`page.evaluateOnNewDocument` now works over BiDi. Before this
milestone it could never succeed — Puppeteer ALWAYS sends
`contexts: [contextId]` with `script.addPreloadScript`, and Veyra
rejected any `contexts` with `unsupported operation`. Two halves,
both required:

- (A) Per-context scoping of init scripts in the engine.
  Init scripts are now records `{id, source, contexts:
  Option<Vec<u64>>, from_bidi}`; `run_scripts` filters by the
  active tab id at the run site, in a single filter+map pass,
  so registration order is preserved (globals and scoped
  scripts interleave as registered). A scoped script runs only
  on its tabs; a global script runs everywhere, as before.
- (B) INVOCATION. A BiDi-registered preload script is
  EVALUATED and, if the completion value is callable, INVOKED
  (`this` = undefined, no args). Puppeteer sends a non-invoked
  arrow function `() => {...}`; under Veyra's old
  execute-as-script contract that silently did nothing. The
  CDP execute-as-script contract is untouched (Playwright sends
  self-invoking sources over CDP; the CDP call site passes
  `None, false`).

The M96 raw gate's bare-statement shape
(`throw new Error('init-boom')`) keeps passing — it is in the
regression suite, and the raw gate re-proves it (step 8).

- `BoaRuntime::call_value_if_callable(value, filename)`
  (`crates/veyra-js/src/runtime.rs`, js impl + no-js stub) —
  resolves via `host_to_boa` → `as_callable()` → calls with
  `this` = undefined, no args. A call throw is converted via
  `boa_error_to_js`, pushed to `errors_staging`, and drained by
  `drain_staging()` (the M96 once-only rule — the caller must
  not record it again). A non-callable value → `Ok(())`
  (silently skipped; see §4.7 for why the WD's TypeError rule
  is not applied).
- `ScriptEntry::invoke_if_callable: bool`
  (`crates/veyra-js/src/executor.rs`) — the Classic arm, on
  `Ok(value)`, calls `call_value_if_callable` when the flag is
  set, pushing a call error to `outcome.errors` only. Both
  `collect_*` construction sites set `false`.
- `InitScript {id, source, contexts, from_bidi}` +
  `init_scripts: Vec<InitScript>`
  (`crates/veyra-engine-api/src/lib.rs`) —
  `add_init_script(source, contexts, from_bidi) -> String`
  (ids `init-{n}`); `remove_init_script` unchanged in shape;
  `run_scripts` filters by `self.browser.active_tab().id`
  (sound: the run site follows `setup_js_for(active_tab.id)`)
  and maps to `ScriptEntry` with
  `invoke_if_callable: script.from_bidi`.
- `EngineCommand::AddInitScript` gains `contexts:
  Option<Vec<u64>>` + `from_bidi: bool`
  (`crates/veyra-devtools/src/actor.rs`); the CDP call site
  (`crates/veyra-devtools/src/server.rs`) passes `None, false`.
- `parse_preload_contexts` + rewritten
  `script_add_preload_script`
  (`crates/veyra-bidi/src/dispatch.rs`) — validation per WD
  §7.6.4.1 (see §3/§4); no other `add_init_script` /
  `init_scripts` users exist in the workspace (grep-verified).
- Engine unit tests: `crates/veyra-engine-api/tests/init_scripts.rs`
  (214 lines, 9 tests — new file; there was no existing
  init-script test seam).
- BiDi unit tests: 3 new tests in `dispatch.rs` `mod tests`
  (validation, arrow-invoked, scoping-real).
- Gate 1 Puppeteer:
  `crates/veyra-bidi/tests/client/puppeteer-preload-contexts-bidi.mjs`
  (190 lines, 7 assertions).
- Gate 1 raw:
  `crates/veyra-bidi/tests/client/raw-preload-contexts-bidi.mjs`
  (406 lines, 9 steps).

## §1. Code map

| Area | File | Change |
| --- | --- | --- |
| Invocation seam | `crates/veyra-js/src/runtime.rs:1830` (js), `:3342` (no-js stub) | `BoaRuntime::call_value_if_callable` |
| Script entry flag | `crates/veyra-js/src/executor.rs:59,167,263,376` | `ScriptEntry.invoke_if_callable`; Classic arm calls it on `Ok(value)` |
| Engine records | `crates/veyra-engine-api/src/lib.rs:489-517,2140,2388-2401` | `InitScript`, `init_scripts`, `add_init_script(source, contexts, from_bidi)`, `run_scripts` filter+map |
| Actor command | `crates/veyra-devtools/src/actor.rs:720,1519,2520` | `AddInitScript {contexts, from_bidi}`; helper + arm |
| CDP call site | `crates/veyra-devtools/src/server.rs` | passes `None, false` (contract untouched) |
| BiDi validation | `crates/veyra-bidi/src/dispatch.rs:2445-2530` | `parse_preload_contexts`; `script_add_preload_script` rewritten |
| Engine tests | `crates/veyra-engine-api/tests/init_scripts.rs` | 9 tests (new file) |
| BiDi tests | `crates/veyra-bidi/src/dispatch.rs` `mod tests` | 3 new tests |
| Gates | `crates/veyra-bidi/tests/client/puppeteer-preload-contexts-bidi.mjs`, `raw-preload-contexts-bidi.mjs` | 7 assertions / 9 steps |

## §2. Gates

### Gate 1 — Puppeteer BiDi (the headline) — green

`puppeteer-preload-contexts-bidi.mjs` → exit 0, 10 OK-lines
(7 assertions; (5) and (6) carry sub-checks). Log:
`~/workspace/m108-logs/gate1-puppeteer-preload-contexts-bidi.log`.

- (1) A gets 42 — `evaluateOnNewDocument(() => {
  window.__a = 42; })`, goto → 42.
- (2) No leak to B — second page, goto → `typeof window.__a`
  is `"undefined"`.
- (4) Persistence across loads — second goto of A, before the
  removal in (3) per the plan → still 42.
- (3) Removal — `removeScriptToEvaluateOnNewDocument`, goto →
  undefined.
- (5) Args — `evaluateOnNewDocument((x) => { window.__arg = x; },
  7)` → goto → 7; A still gets 42 alongside it (5b). The args
  live inside the arrow body and only run on invocation, so
  this proves the call, not just the evaluation.
- (6) B gets its own value — `evaluateOnNewDocument` on B with
  `window.__b = 99` → B gets 99 (6a); goto A → `window.__b`
  undefined (6b); A keeps 42 (6c).
- (7) Throwing script — `evaluateOnNewDocument(() => { throw
  new Error('preload-boom'); })` → goto → exactly ONE
  `pageerror` carrying 'preload-boom'. The `pageerror` route
  delivered (first choice in the plan); no BiDi-log fallback
  was needed. `pageerror` fires only for `log.entryAdded`
  type `"javascript"` (M96), so this is itself proof of the
  wire type.

### Gate 1 — raw BiDi (the command + the scoping) — green

`raw-preload-contexts-bidi.mjs` → exit 0, 9/9 steps. Log:
`~/workspace/m108-logs/gate1-raw-preload-contexts-bidi.log`.

- (1) Scoped add with `contexts: [A]` → success + script id.
- (2) Scoped script runs on A's next load (bare statement
  `globalThis.__scoped = 7;` → 7).
- (3) It does not leak to B (undefined).
- (4) A global script runs on B's next load too (8).
- (5) Removal is targeted — scoped stops on A, global keeps
  running (8).
- (6) A BiDi-registered arrow function is evaluated and CALLED
  (`() => { globalThis.__arrow = 42; }` → 42).
- (7) A bare statement still executes as a classic script
  (`globalThis.__bare = 3;` → 3).
- (8) A throwing bare statement — the M96 case (d) shape
  `throw new Error('init-boom')` — produces exactly ONE
  `log.entryAdded` of type `"javascript"`, level `"error"`,
  with a positive integer timestamp and source realm/context
  strings naming the tab.
- (9) Validation errors: unknown context → `no such browsing
  context`; empty `contexts` → `invalid argument`; non-string
  entry → `invalid argument`; `sandbox` → `unsupported
  operation`; non-empty `arguments` → `unsupported operation`;
  `contexts` + `userContexts` → `invalid argument`;
  `userContext: "default"` → accepted (global);
  `userContext: "other"` → `no such browsing context`;
  `removePreloadScript` with an unknown id → `no such script`.

### Gate 2 — unit tests + battery + fuzz + M11

- Engine: `cargo test --offline -p veyra-engine-api --test
  init_scripts` → **9/9**. Covers: global runs on every tab;
  scoped runs only on its tab; BiDi arrow invoked; bare
  statement executed; function-declaration statement NOT
  invoked (`typeof window.__decl` stays `"function"` — the
  declaration defines the binding, the body never runs, so it
  is never overwritten with 4) and is not an error; throwing
  BiDi script surfaces exactly once in `script_errors()` and
  a later script still runs; registration order preserved
  (`abc` in scope, `ac` out of scope); removal stops it;
  a scoped script for a closed tab is harmless.
  - One test fix during the build: the first version asserted
    `window.__decl` was undefined after a function-declaration
    statement — wrong, because the declaration itself creates
    the global binding (the function). The corrected assertion
    is `typeof === "function"` (defined, never called).
- BiDi: `cargo test --offline -p veyra-bidi --lib
  dispatch::tests::preload` → **4/4** (3 new + the M96
  `preload_script_is_real_and_removable`). Full lib count in
  the battery line below.
  - One test fix during the build: the first version expected
    a NUMERIC `contexts` entry (`[1]`) to register. The
    implementation (correctly — WD `contexts` is
    `[+BrowsingContext]`, string ids only) rejects it with
    `invalid argument`. The test now asserts numeric AND
    non-numeric-string entries are both `invalid argument`.
- Battery: default **1501/0**, realtext **1521/0**, nodefault
  **1501/0 effective** (1500/1 as-run — the single failure is
  `unresolvable_host_is_a_dns_error`, the known DNS-timeout
  flake: 30.08 s "request timed out" under load; isolated
  re-run passes in 0.12 s, log
  `~/workspace/m108-logs/flake-rerun-dns.log`), stub **52/0**,
  TND **73/47** (unchanged — failing binaries identical to the
  M107 baseline: 3/10, 2/2, 0/14, 0/12, 0/9), fuzz
  **2000/2000** (0 panics, slowest 956 µs #1710), M11 ✓✓,
  cross-check **4648** = 4612 + 3×12 (N = 12 new tests: 9
  engine + 3 BiDi; +12 in each of default/realtext/nodefault).
  Battery ran 23:47:19–00:20:00 WIB. Full BiDi lib in the
  default phase: **81/81** (M107: 78).
- Regressions: **119/119**, fail=0 (suite 117 → 119: the two
  new gates join via the `puppeteer-*.mjs` glob and the named
  raw run).
- Raw: **11/11**. Gate 3: **23/23**.
- Probes: modern 11/11 both (from the regression logs);
  old probe 2/3 as-run → **3/3 release proof** (Wikipedia
  failed the DEBUG run at the `screenshot` step — the known
  10 s timeout flake, goto 9,157 ms; release proof with
  30 s timeouts: Wikipedia goto 3,370 ms, log
  `~/workspace/m108-logs/proof-old-probe-release.log`, proof
  copy diff-verified and deleted).

### Gate 3 — regressions, raw, gate3, probes — green

- Regressions: **119/119**, fail=0.
- Raw: **11/11** (10 old + the new `raw-preload-contexts`).
- Gate 3: **23/23**.
- Probes: modern 11/11 both; old probe 2/3 as-run → 3/3
  release proof (see the Gate 2 battery bullet for the
  Wikipedia flake detail).

## §3. The WD finding (verified from the published text)

Source: W3C WebDriver BiDi, TR 2026-02-10
(`https://www.w3.org/TR/2026/WD-webdriver-bidi-20260210/`),
read 2026-11-21. All section numbers below are that snapshot.

### §3.1 `script.addPreloadScript` — §7.6.4.1, remote-end steps 1–12

CDDL:

```
*script.AddPreloadScriptParameters* = {
  *functionDeclaration*: text,
  ? *arguments*: [*script.ChannelValue],
  ? *contexts*: [+browsingContext.BrowsingContext],
  ? *userContexts*: [+browser.UserContext],
  ? *sandbox*: text
}
```

Steps (condensed, verbatim in substance):

1. If *command parameters* contains both `userContexts` AND
   `contexts`, return error `invalid argument`.
2–3. *function declaration* = the `functionDeclaration` field;
   *arguments* = the `arguments` field if present, else an
   empty list.
4–5. *user contexts* = a new set; *navigables* = null.
6. If `contexts` is present: for each *navigable id*, get a
   navigable with that id; if it is not a top-level
   traversable, return `invalid argument`; append it to
   *navigables*.
7. Otherwise, if `userContexts` is present: for each *user
   context id*, get the user context; if null, return `no such
   user context`.
8. *sandbox* = the `sandbox` field if present, else null.
9–12. *script* = a fresh UUID; set
   *preload script map*[*script*] to a struct with `function
   declaration`, `arguments`, `contexts` (*navigables*),
   `sandbox`, `user contexts`; return `{"script": script}`.

Two readings that matter for §4:

- **Empty `contexts`**: no step errors on it — the step-6 loop
  simply iterates zero times. The rejection comes from the
  CDDL: `+` is one-or-more, so `[]` fails type validation →
  `invalid argument`. Veyra's rejection is CDDL-based, recorded
  as such.
- **Unknown id**: step 6 calls "get a navigable", whose
  §7.3.2.1 step 2 is: "If there is no navigable with navigable
  id *navigable id* return error with error code `no such
  frame`." The WD literal for an unknown tab is therefore
  `no such frame` — Veyra answers `no such browsing context`
  instead (deviation §4.5).

### §3.2 Running preload scripts — §7.6.2, "run WebDriver BiDi preload scripts"

Given *environment settings*, for each session in the active
BiDi sessions, for each preload script in the session's map:

- 5.1: skip if the script's non-empty `user contexts` lacks
  this user context id.
- 5.2: skip if the script's non-null `contexts` lacks this
  navigable's top-level traversable id.
- 5.3: if `sandbox` is not null, get-or-create a sandbox realm;
  else the environment realm.
- 5.5–7: one channel per argument (`create a channel`).
- 11: evaluate the function body (§7.6.4.3 "evaluate function
  body": the declaration is PARENTHESIZED — `"(" +
  declaration + ")"` — then created as a classic script).
- 12: abrupt completion → report an exception for the
  exception-reporting global. The loop does NOT return here:
  the next script still runs (the spec's own note: "if
  executing a preload script fails, the exception is reported
  in the realm, other preload scripts run as normal").
- 13–14: *function object* = the completion value; if
  `IsCallable` is false, create a TypeError and report it.
- 16: `Call(function object, null, deserialized arguments)`.
- 18: abrupt completion → report an exception.

### §3.3 Puppeteer 25.18.1 (pinned sources, re-verified)

- `bidi/Page.js` `evaluationExpression(fun, ...args)` returns
  `` `() => {${evaluationString(fun, ...args)}}` `` — a
  NON-invoked arrow function wrapping the given function; args
  are inlined into the expression string (no BiDi `arguments`
  are sent).
- `bidi/core/BrowsingContext.js` `addPreloadScript` always
  sends `contexts: [this]` — every `evaluateOnNewDocument`
  carries a `contexts` list.
- `bidi/Page.js` `evaluateOnNewDocument` returns
  `{identifier: script}`; `removeScriptToEvaluateOnNewDocument(id)`
  calls `removePreloadScript(id)`.

## §4. Deviations from the plan / open questions settled

Plan §4 Q1 — the WD's "add a preload script" steps, exact
wording: settled in §3.1/§3.2 above. Empty `contexts` →
`invalid argument` (CDDL `+`, not a step); `contexts` +
`userContexts` → `invalid argument` (step 1 — the WD names
the PLURAL `userContexts` only; the singular `userContext` is
Veyra's pre-existing non-WD form, and the same rule is applied
to it by analogy); `sandbox` → the WD ACCEPTS and stores it
(step 8) — Veyra rejects, §4.1; `arguments` → the WD stores
them and creates a channel per arg (§7.6.2 steps 5–7, 16) —
Veyra rejects non-empty, §4.2.

### §4.1 `sandbox` → `unsupported operation` (WD step 8 accepts it)

Deliberate deviation, as the plan's default anticipated. The
WD stores the sandbox and runs the script in a sandbox realm
(§7.6.2 step 5.3). Veyra has no separate sandbox globals —
M107's named-alias model is acceptable for an evaluate target
(where the caller names the realm explicitly), but for a
preload script the sandbox IS the isolation guarantee: running
a "sandboxed" preload script in the main global would be a
fake success. Refused honestly instead. A present string →
`unsupported operation`; present non-string non-null →
`invalid argument` (CDDL `sandbox: text`); absent or null →
fine. Revisit after M111 (runtime-per-sandbox).

### §4.2 Non-empty `arguments` → `unsupported operation`

Deliberate deviation, as the plan's default anticipated. The
WD takes channel values and creates a channel per argument
(§7.6.2 steps 5–7; the channel is a builtin function the
script receives as its argument). Veyra has no channel-value
conversion layer for preload invocation, so a present,
non-empty list is honestly refused. Absent or empty is fine;
non-array → `invalid argument` (the CDDL is a list). Named
follow-up (§5): a channel-value conversion layer. Puppeteer
is unaffected — it inlines args into the expression (§3.3).

### §4.3 A function-DECLARATION statement is NOT invoked (plan §4 Q3)

Settled: no — following the plan, not the WD's letter. The WD
parenthesizes the declaration before evaluating (§7.6.4.3
"evaluate function body"), so under the WD a declaration
statement `function f() {...}` evaluates as a function
expression, IS callable, and IS called (step 16). Veyra
deliberately does NOT parenthesize: it evaluates the
declaration as a classic script, so the M96 bare-statement
shape `throw new Error('init-boom')` keeps working — inside
parens it would be a SyntaxError and the log entry would not
contain `init-boom`. Consequence, recorded: a declaration
statement defines the global binding but is never called
(engine test asserts `typeof window.__decl === "function"` and
no error). A client that wants the WD behavior sends a
function EXPRESSION (`() => {...}` or `(function () {...})`),
which Veyra invokes. Puppeteer never sends a bare declaration
statement (it always wraps in an arrow, §3.3).

### §4.4 Invocation seam (plan §4 Q2)

The seam is the engine's `run_scripts` path, not a wrapper at
registration: `ScriptEntry.invoke_if_callable` (set from
`InitScript.from_bidi`) + `BoaRuntime::call_value_if_callable`
in the executor's Classic arm. The `from_bidi` flag flows
`script_add_preload_script` → actor `AddInitScript` → engine
`add_init_script(source, contexts, from_bidi)` → `ScriptEntry`.
The plan's alternative (wrapping at registration with a parse
check) was not taken: it would duplicate the evaluator's
judgment at registration time (deciding arrow-expression vs
bare statement vs declaration from source text), while the
runtime seam reuses the evaluator's own completion value and
cannot misclassify. The M96 bare-statement shape still passes
(raw gate steps 7–8; the M96 gate is in the regression suite).

### §4.5 Unknown tab → `no such browsing context` (WD: `no such frame`)

Per the plan. The WD literal is `no such frame` (§7.6.4.1
step 6 → §7.3.2.1 step 2). Every other context-scoped Veyra
command answers `no such browsing context`, so this command
does too. The error is raised by `require_target` during
`parse_preload_contexts` (liveness is checked at registration,
not at run time).

### §4.6 `contexts` entries must be strings naming live tabs

`contexts` must be an array (else `invalid argument`); each
entry must be a string parseable as a `u64` tab id (a numeric
entry like `[1]` and a non-numeric string like `["abc"]` are
both `invalid argument` — the WD's `BrowsingContext` ids are
strings, and Veyra's tab ids are numeric). Unknown tab →
§4.5. Note the doc comment on `parse_preload_contexts` says
"a non-string or non-numeric entry" — meaning a non-string,
or a string that is not numeric.

### §4.7 Non-callable completion → silently skipped (WD step 14: TypeError)

Deliberate deviation. The WD reports a TypeError when the
evaluated function body is not callable (§7.6.2 step 14) —
but that rule assumes parenthesized evaluation, where the
completion value is always the function. Under Veyra's
classic-script evaluation a bare statement completes with its
own value (`window.__raw1 = 1;` completes with `1`), so
applying the TypeError rule would spuriously error EVERY
bare-statement preload script — including the M96 shape.
Instead: callable → called; non-callable → skipped, no error.
A throwing call still surfaces exactly once (M96 staging;
§0).

### §4.8 Call `this` is undefined (WD step 16: null)

Minor, recorded. The WD calls with `this` = null. Veyra
passes undefined (`call_function_on_inner` precedent for
`None`). For arrow functions — everything Puppeteer sends —
`this` is unobservable. For a non-arrow function expression
in sloppy mode both collapse to the global object; in strict
mode the WD gives null where Veyra gives undefined.

### §4.9 Registration order preserved (plan §4 Q4)

No behavior change. `run_scripts` does a single filter+map
pass over `init_scripts`, so globals and scoped scripts run
in registration order, with out-of-scope scripts skipped in
place. Engine test
`registration_order_preserved_across_global_and_scoped`
proves `abc` in scope and `ac` out of scope.

### §4.10 Scoped script for a closed tab stays registered

Recorded, not a fix. A script scoped to a tab that later
closes simply matches no live tab on later loads — harmless.
Engine test `scoped_script_for_closed_tab_is_harmless` proves
it (no error, no run). No prune-on-close was added; the
registry is small and `removePreloadScript` still removes it.

### §4.11 CDP contract untouched

The CDP call site passes `contexts: None, from_bidi: false`,
so CDP init scripts keep the execute-as-script contract
(Playwright sends self-invoking sources). The `from_bidi`
flag is the only thing selecting evaluate-then-call, and it
is set only by the BiDi command.

### §4.12 Singular `userContext` vs plural `userContexts`: two error codes

Pre-existing inconsistency, kept and recorded. The WD form
`userContexts` follows the WD: unknown id → `no such user
context` (step 7.2). The Veyra-only singular `userContext`
keeps its existing behavior: unknown id → `no such browsing
context`. Both accept `"default"` (global). Both, when
combined with `contexts`, → `invalid argument` (step 1, by
analogy for the singular form).

## §5. Open items / follow-ups (NOT this milestone)

- A channel-value conversion layer for preload `arguments`
  (§4.2) — unblocks WD-faithful `arguments`.
- Sandboxed preload scripts (§4.1) — revisit after M111
  (runtime-per-sandbox); the rejection is the honest
  placeholder until then.
- WD-faithful parenthesized evaluation + the step-14
  TypeError rule (§4.3, §4.7) — would need the M96
  bare-statement contract to change; not now.
- `script.createRealm` re-vet against the WD if/when the
  command lands in a later WD snapshot (carried from M107).
- Preload scripts are stored engine-global (`init_scripts` on
  `Engine`), shared across BiDi sessions; the WD stores them
  per session (§7.6.4.1 steps 10–11, §7.6.2 step 5 iterates
  all active sessions' maps). Pre-existing (M96 shape), not
  introduced by M108; session-scoped storage is a named
  follow-up if multi-session isolation is ever required.
- Dedicated-worker realms (`unsupported operation` today,
  carried from M107).
- The M106 §4.4 gate-fixture layout quirk (button flow height
  = line-height, not border-box) — carried, unrelated.

## §6. Log index

- Builder logs: `~/workspace/m108-logs/` (all four suite
  drivers copied from `~/workspace/m107-logs-v/`, differing by
  exactly the `L=` line; `run-raw.sh` + `run-regressions.sh`
  additionally gain the `raw-preload-contexts-bidi.mjs` named
  run).
- Engine unit tests: `cargo test --offline -p veyra-engine-api
  --test init_scripts` → 9/9.
- BiDi unit tests: `cargo test --offline -p veyra-bidi --lib
  dispatch::tests::preload` → 4/4 (3 new).
- Gate 1 Puppeteer:
  `crates/veyra-bidi/tests/client/puppeteer-preload-contexts-bidi.mjs`
  → exit 0, 10 OK-lines (7 assertions).
- Gate 1 raw:
  `crates/veyra-bidi/tests/client/raw-preload-contexts-bidi.mjs`
  → exit 0, 9/9 steps.
- Battery: default 1501/0, realtext 1521/0, nodefault 1501/0
  effective (1500/1 as-run, known DNS flake, isolated re-run
  0.12 s pass), stub 52/0, TND 73/47; fuzz 2000/2000; M11 ✓✓;
  cross-check 4648. Full BiDi lib 81/81 (M107: 78).
- Regressions: 119/119, fail=0.
- Raw: 11/11. Gate 3: 23/23. Probes: modern 11/11 both;
  old probe 2/3 as-run → 3/3 release proof (Wikipedia goto
  3,370 ms).

## §7. Parent verification (parent only)

Parent-verified 2026-11-21 ~08:20 WIB, from own builds, own
runs, code reads, and an independent WD spot-check. Parent
logs: `~/workspace/m108-logs-v/` (all four drivers copied
from `~/workspace/m108-logs/`, differing by exactly the `L=`
lines). **Verdict: GREEN.**

### §7.1 Parent tallies (own builds, own runs — match the builder everywhere)

- Builds: `cargo build --offline` (debug, 22 s) + `--release`
  (3 s), both clean, 0 warnings in the tail.
- Gate 1 Puppeteer: exit 0, 10 OK-lines (7 assertions).
  Log `gate1-puppeteer-preload-contexts-bidi.log`.
- Gate 1 raw: exit 0, 9/9. Log
  `gate1-raw-preload-contexts-bidi.log`.
- Engine unit `init_scripts`: **9/9**; BiDi preload filter:
  **4/4**; full BiDi lib: **81/81**.
- Battery (07:42–07:53 WIB): default **1501/0**, realtext
  **1521/0**, nodefault **1501/0** (clean — no flake on the
  parent run; the builder's as-run 1500/1 was the known DNS
  flake, isolated re-run 0.12 s pass), stub **52/0**, TND
  **73/47** (see §7.2), fuzz **2000/2000** (0 panics,
  slowest 962 µs #1710 — builder: 956 µs, same iteration),
  M11 ✓✓ (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged`), cross-check **4648/47**
  = 4612 + 3×12.
- Regressions: **119/119**, fail=0. Raw: **11/11**. Gate 3:
  **23/23**.
- Probes modern: **11/11 BiDi + 11/11 CDP** (counted from
  the parent regressions logs, `firstFailure: null` per
  site). Old probe: 2/3 as-run → **3/3 release proof**
  (Wikipedia failed the DEBUG run at `screenshot` — the
  known 10 s timeout flake, goto 8,193 ms; release proof
  with 30 s timeouts: Wikipedia goto **3,378 ms**,
  bodyChars 109,512, textContent 146,729; log
  `proof-old-probe-release.log`, proof copy diff-verified
  and deleted).

### §7.2 TND count — the paired method needs the lib target too

The parent's first paired count gave **65** passed, not 73:
it paired only `Running tests/*.rs` binaries and missed the
one lib-unittest result line (`unittests src/lib.rs
(veyra_engine_api-…)`, 8 passed / 0 failed). Raw-grep sum
73 + corrected paired count 65 + 8 = 73. **Both methods
agree: TND = 73/47**, failing binaries identical to the
M107 baseline (3/10, 2/2, 0/14, 0/12, 0/9). Lesson for
the next parent: the M107 "two independent counts" rule
stands, but the pairing must include lib targets — a
paired count that only covers `tests/*.rs` undercounts by
exactly the lib unittests.

### §7.3 WD spot-check (parent, independent read of the published TR)

The builder's §3.2 step-11 claim is confirmed verbatim
from TR 2026-02-10, "evaluate function body": "Note: the
*function declaration* is parenthesized and evaluated",
step 2 concatenates `"(" + declaration + ")"` and creates
a classic script from it. The parent also confirmed the
consequence the builder draws in §4.3: `(throw new
Error('init-boom'))` is a SyntaxError (a `throw` is a
statement, not an expression), so parenthesizing would
break the M96 bare-statement contract. **The
no-parenthesization deviation (§4.3) and the silent skip
of non-callable completions (§4.7) are accepted as a
documented superset contract**: Veyra evaluates the
declaration as a classic script, then calls the completion
value if callable. Every bare-statement preload keeps
working; every function expression gets called; the WD's
TypeError rule cannot apply to the superset without
spuriously erroring bare statements.

### §7.4 Deviations accepted

- §4.1 `sandbox` → `unsupported operation`: accepted. The
  WD accepts and stores it, but for a preload script the
  sandbox IS the isolation guarantee; running it in the
  main global would be a fake success. Revisit after M111.
- §4.2 non-empty `arguments` → `unsupported operation`:
  accepted. No channel-value conversion layer exists;
  Puppeteer is unaffected (args are inlined).
- §4.5 unknown tab → `no such browsing context` (WD:
  `no such frame`): accepted — Veyra-wide convention for
  every other context-scoped command.
- §4.8 call `this` = undefined (WD: null): accepted.
  Unobservable for arrow functions (everything Puppeteer
  sends); in sloppy mode both collapse to the global
  object; only a strict-mode non-arrow function could
  observe `undefined` vs `null`.
- §4.12 singular `userContext` vs plural `userContexts`
  error codes: accepted, pre-existing inconsistency kept
  and recorded.
- §4.4 invocation seam (runtime, not registration-time
  wrapping): accepted — the runtime seam reuses the
  evaluator's own completion value and cannot misclassify
  a declaration shape from source text. The parent
  verified the Classic-arm code read: on `Ok(value)` the
  call runs only when `invoke_if_callable` is set, and a
  call throw goes to `outcome.errors` only (the staging
  record is made once inside `call_value_if_callable`);
  on `Err` the M96 path records it and the call never
  runs. The once-only rule is proven by the engine test
  (`bidi_throwing_arrow_surfaces_exactly_once`) and by
  gate (7) (exactly one `pageerror`).
- §5 new finding (parent notes): preload scripts are
  stored engine-global and shared across BiDi sessions,
  where the WD stores them per session (§7.6.4.1 steps
  10–11). Pre-existing (M96 shape), NOT introduced by
  M108; session-scoped storage is a named follow-up.
  Recorded, not a blocker.

### §7.5 Code reads (parent)

- `dispatch.rs` `parse_preload_contexts` + rewritten
  `script_add_preload_script`: validation order matches
  the eval (step-1 combination check first, then
  contexts, then userContexts, then singular userContext,
  then sandbox, then arguments). `require_target`
  liveness at registration. No other `add_init_script` /
  `init_scripts` users exist in the workspace (parent
  grep — only engine, actor, CDP server site, BiDi
  dispatch, and the new test file).
- Engine `InitScript` + `run_scripts` filter: single
  filter+map pass over `init_scripts`, active-tab id
  from `self.browser.active_tab().id`, registration order
  preserved (globals and scoped interleave as registered);
  `invoke_if_callable: script.from_bidi`.
- CDP server site passes `(None, false)` — contract
  untouched; the `from_bidi` flag is the only selector.
- Gate scripts read in full: the Puppeteer gate orders
  (4) before (3) per the plan and baselines `pageerror`
  counts against a `before` snapshot; the raw gate's 9
  steps match the eval's list.

### §7.6 Parent fix (comment only, gate-script class)

The `bidi_function_declaration_statement_is_not_invoked`
test's header comment said "the declaration just defines
nothing" — wrong: the declaration DOES define the global
binding (the function); only the body never runs. The
assertion itself was already correct (`typeof ===
"function"`). Parent corrected the comment in place;
engine tests re-run **9/9** after the edit. No code
change, no re-verification of the suites needed (the
change is a comment in a test file; the test binary was
rebuilt and re-run).

### §7.7 Verdict

**M108 DONE.** `page.evaluateOnNewDocument` works over
BiDi for the first time: scoped to the page's own tab,
the arrow function actually invoked, the throwing case
surfacing exactly once. The two deviations that matter
(no-parenthesization, no sandbox) are honest, recorded,
and each has a named revisit (M111 for the sandbox; a
WD-faithful parenthesized evaluation would need the M96
bare-statement contract to change). Suite 117 → **119**.

