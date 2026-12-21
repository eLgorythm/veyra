# M96 Evaluation — exception surfacing (`script_errors()` → BiDi/CDP)

Milestone M96 surfaces script errors recorded by
`Engine::script_errors()` as driver-visible events: BiDi
`log.entryAdded` (type `"javascript"`, level `"error"`) and
CDP `Runtime.exceptionThrown`. It closes the second M89
follow-up: the TodoMVC bundle throw (M89 H4) was recorded
only in `Engine::script_errors()` and never reached either
driver (M89 H2) — a timer throw, an evaluate throw, and a
load-time throw were all equally silent.

## 0. Audit (parent, 2026-11-19)

See `docs/M96_PLAN.md` §0 for the full audit. The facts that
shaped the build:

- The console diff-by-count pattern already existed at three
  `actor.rs` before-sites (`navigate_on_tab_with` :2733,
  `evaluate_on_tab` :2834, `call_function_on_tab` :2913),
  with `console_new` (:1536) as the tail helper. All
  navigation paths funnel through `navigate_on_tab_with`
  (`navigate_on_tab` :2511, `navigate_history_on_tab` :2530,
  Reload) — all JS-running paths go through one of the three
  sites, including `addInitScript` `runImmediately` (which
  goes through `actor.evaluate`).
- CDP already had `js_error_to_exception_details`
  (`protocol.rs:347`) with a process-wide `NEXT_EXCEPTION_ID`
  starting at 1, `parse_boa_position` (:330, 0-based,
  `(0,0)` unparseable), `text: "Uncaught"`, and
  `exception: {type:"object", subtype:"error", description:
  message}` — reused, not duplicated. BiDi had its own
  result helper (`dispatch.rs:877`).
- `JsError` (`veyra-js/src/runtime.rs:128`) is
  `{message, filename: Option<String>, line: Option<u32>}` —
  no column, no stack. `epoch_now()` (`server.rs:110`)
  returns `SystemTime` seconds as f64 — the Runtime
  timestamp precedent.
- CDP console emit sites (`console_event_texts`,
  `server.rs:1298`): :1609 (NavigateToHistoryEntry), :2429
  (Page.navigate), :2467 (Page.reload), :3291
  (Runtime.evaluate), :3469 (Runtime.callFunctionOn), :3680
  (addScriptToEvaluateOnNewDocument runImmediately). BiDi
  console emit sites (`console_to_log_events`,
  `dispatch.rs:1014`): :1566 (navigate), :1635/:1685
  (traverseHistory), :1836 (reload), :1982
  (script_evaluate), :2110 (script_call_function).

### 0.1 What the audit missed: two recording gaps

The plan assumed `script_errors()` already contained every
throw the diff needed to surface. Reading the runtime during
the build showed it did not:

- **Direct `eval` / `eval_awaited` / `call_function_on_inner`
  throws were return-only.** A throwing `Runtime.evaluate`
  or `Runtime.callFunctionOn` returned `Err(JsError)` and
  never touched `script_errors`. Only load-time throws (via
  `runtime.record_script_error` in `executor.rs:350,361,388`)
  and callback/timer throws (via `errors_staging`, e.g.
  `runtime.rs:2415,2458`) were recorded. So the plan's
  diff — without a recording change — would have surfaced
  load-time and timer throws but NOT evaluate/callFunction
  throws (plan case (b)). The build records them (see §1.1).
- **The executor double-record.** Once `eval` records, the
  Classic arm's `record_script_error` would double every
  load-time throw. Removed (see §1.1).

### 0.2 What the audit missed: the diff itself loses errors

Two holes in a literal per-command tail-diff (see §2.2,
§2.3 for the fixes, both pinned by actor tests):

- **Idle-tick errors.** The M32 tick fires timers while the
  actor waits between commands (`actor.rs:2444`). An error
  recorded there is already in the list when the next
  command takes its `before` count — the tail is empty.
  This is the M89 H2 shape itself: the diag's timer throw
  fired during the 10 s sleep and the next evaluate saw
  nothing.
- **Recreation with equal counts.** The plan's model —
  "recreated ⟺ the list is shorter than `before`" — fails
  when the new document records at least as many errors as
  the old one had (old = 1, new = 1 → the tail is empty).

## 1. Design (as built)

### 1.1 Recording: a throw is recorded where it is returned

`crates/veyra-js/src/runtime.rs` — every JS-throw return
path in the js build now also pushes the error to
`errors_staging` (drained to `script_errors` by the
existing `drain_staging` at the end of each call):

- `eval` (:1570): direct-eval `Err` → staging. Doc comment
  notes the executor's Classic arm relies on this.
- `eval_awaited` (:1592): direct-eval `Err` → staging.
- `await_promise_value` (:1653): `Rejected` → staging (a
  promise that never settles stays a host error, unrecorded).
- `call_function_on_inner` (:1712): function-source eval
  `Err`, JSON-arg eval `Err`, and `callable.call` `Err` →
  staging. NOT recorded: not-callable, `resolve_object`,
  `host_to_boa`, and `NodeSharedId` failures — those are
  host errors (the dispatchers map them to transport
  errors, never to `exceptionDetails`).
- `executor.rs` Classic arm (:350): the
  `runtime.record_script_error(err)` line is REMOVED —
  `eval` already recorded it; keeping it doubled every
  load-time throw. The module arm still records via
  `record_script_error` (`eval_module` does not go through
  `eval`, so no double there); the cap-skip arm likewise.

No stack is ever fabricated: `JsError` has no stack field,
and none was added.

### 1.2 The actor diff: watermark + recreation-aware

`crates/veyra-devtools/src/actor.rs`:

- `NavigateReply` (:225) and `EvaluateOutcome` (:243) each
  carry `script_errors_new: Vec<JsError>` next to
  `console_new`.
- `script_errors_new(engine, delivered, recreated)` (:1566):
  the tail of `script_errors()` after the watermark, or the
  WHOLE post-command list when the runtime was recreated.
  `delivered` is the per-tab watermark (see below);
  `recreated` is true when the command navigated. The
  `len < delivered` arm stays as belt-and-braces for any
  future clear path.
- The watermark lives in `engine_thread_main`:
  `errors_delivered: HashMap<u64, usize>`, one entry per
  tab, threaded through `navigate_on_tab_with`,
  `navigate_on_tab`, `navigate_history_on_tab`,
  `evaluate_on_tab`, `call_function_on_tab`. Each diff site
  reads it before the command and stores
  `engine.script_errors().len()` after the diff. Tab ids are
  minted monotonically and never reused
  (`veyra-core/src/browser.rs:165`), so a stale entry can
  never collide with a new tab; `CloseTarget` still drops
  it. Early returns (no such target, failed navigate) do not
  touch the watermark — undelivered errors stay deliverable
  by the next command.
- Navigate site: `recreated = true` — the diff only runs on
  success, and every successful navigation recreates the
  runtime (`setup_js_for` → `release_document` clears the
  list; all navigation paths funnel through
  `load_html_impl` :4403).
- Evaluate / callFunction sites: `recreated =
  navigated.is_some()` — the M57 loader-id check. A
  same-document URL change (`pushState`) does not recreate,
  so the tail is correct there.

Console is untouched: `console_new` keeps its per-command
`before` (the plan's non-goal). Note the console diff has
the SAME idle-tick hole (§0.2) — pre-existing, M21; the
error diff's watermark is the pattern a future console fix
would follow.

### 1.3 BiDi: `log.entryAdded`, type `"javascript"`

`crates/veyra-bidi/src/dispatch.rs`:

- `errors_to_log_events` (:1069, next to
  `console_to_log_events`): per new error, one event with
  `level: "error"`, `source: {realm: realm_id(target_id),
  context: context_id(target_id)}`, `text: err.message`,
  `timestamp: epoch_ms()`, `type: "javascript"`. Same
  subscription gating as the console events
  (`wants_event(state, session, "log.entryAdded")`). NO
  `stackTrace`, NO `exceptionDetails`.
- Wired at all six console sites (:1601 navigate, :1672
  traverseHistory early arm, :1724 traverseHistory, :1877
  reload, :2025 script_evaluate, :2155 script_call_function):
  `let mut events = console_to_log_events(...);
  events.extend(errors_to_log_events(...))` — console
  first, then the exception events.

### 1.4 CDP: `Runtime.exceptionThrown`

`crates/veyra-devtools/src/server.rs`:

- `exception_event_texts` (:1343, next to
  `console_event_texts`): per new error, one event with
  `params: {exceptionDetails:
  js_error_to_exception_details(err,
  Some(exception_url(err, url))), timestamp:
  self.state.epoch_now()}`. `timestamp` uses `epoch_now`
  (seconds, float) like the other Runtime events. Same
  (un)gating as the console events — see §2.5.
- Wired at all six console sites (:1609
  NavigateToHistoryEntry, :2429 navigate, :2467 reload,
  :3291 evaluate, :3469 callFunctionOn, :3680
  runImmediately): console first, then the exception events.
  In the evaluate/callFunctionOn arms the `console_texts`
  binding is renamed `event_texts` (it now carries console
  AND exception events) in both arms' Ok and Err returns.
- `exception_url` (`protocol.rs:352`, new, with a unit
  test): the throwing script's URL when `JsError.filename`
  names a real one (`data:` prefix or containing `://`),
  else the document URL the command ran against. So an
  external-script throw reports the bundle URL, an inline
  throw (`"script:N"`) reports the document URL, and a
  driver evaluate (`"<devtools>"`) reports the document URL
  — the placeholder filenames never leak into the event.

## 2. Deviations from the plan (found during the build)

### 2.1 BiDi `type` is `"javascript"`, not `"exception"` (plan §1 wrong)

The plan says `type: "exception"`. The BiDi spec has no
such type: a log entry's `type` is `"console"` or
`"javascript"` only (MDN `log.entryAdded` — an unhandled JS
error is `"javascript"`). Puppeteer 25.16.0 proves the
point concretely in the vendored client:
`isJavaScriptLogEntry` (`node_modules/puppeteer-core/lib/
puppeteer/bidi/util.js:68`) is `type === 'javascript'`, and
any other type falls to the `"Unhandled LogEntry"` branch
(`bidi/Frame.js:245`) — a `type: "exception"` event would
NEVER surface as `pageerror` in Puppeteer (or Playwright,
same mapping). The event is `"javascript"`; `pageerror`
firing in the gate script is itself proof of the type. The
plan's gate assertion is corrected the same way (the BiDi
gate asserts the raw `type: "javascript"` in its raw half).

### 2.2 The diff needs a watermark, not a per-command `before` (plan §1 incomplete)

The plan's diff — record `errors_before` at each site, tail
after it — cannot see errors a timer records during the
idle tick between commands (§0.2): the next command's fresh
count already includes them. The first CDP gate run proved
it live: cases (a) and (b) passed, case (c) (timer throw)
produced 0 events. The build keeps a per-tab delivered
watermark in the engine thread instead (§1.2). The plan's
three `before` sites are still the three diff sites; only
the baseline changed (persistent watermark vs fresh count).
The console diff is NOT changed (non-goal).

### 2.3 The diff is recreation-aware, not len-compared (plan §1 model wrong)

The plan's "recreated ⟺ `len < before`" fails when the new
document records at least as many errors as the old one
had (old = 1, new = 1 → empty tail, new error lost — pinned
by the actor test `script_errors_new_diffs_by_count`,
which navigates to a throwing page after a throwing
evaluate). The build uses a reliable signal instead:
navigate site always recreated on success; evaluate sites
use the M57 loader-id check (§1.2).

### 2.4 CDP `exceptionId` is process-wide, not per-target (plan §1 wording wrong)

The plan says "per-target monotonically increasing from
1". The existing helper `js_error_to_exception_details`
already mints from a process-wide `NEXT_EXCEPTION_ID`
(starting at 1), and its doc says "each thrown expression
gets a fresh id, as in Chrome". Reusing the helper keeps
the event and the evaluate result mapping in agreement
(the same throw gets one id in both places only if the
counter is shared — a per-target counter in the event path
would disagree with the result path). The gate asserts the
ids strictly increase across the run. No new counter was
added.

### 2.5 CDP gating: `runtime_enabled` is set but never read (pre-existing)

The plan says "emit only to sessions with `Runtime`
enabled (same gating as `consoleAPICalled`)". Reading the
server: `runtime_enabled` (`server.rs:945`) is set on
`Runtime.enable` (:3227) / disable (:3234) and never read
anywhere — `consoleAPICalled` events are NOT gated on it
(they go to the issuing session via `extra`
unconditionally). The exception events mirror that exactly:
same helper shape, same issuing-session delivery, no
additional check. Changing console gating is out of scope.

### 2.6 The recording gap (§0.1) — the plan assumed `script_errors()` was complete

Fixed as §1.1. The plan's case (b) (evaluate throw) would
have produced a result `exceptionDetails` but NO event
without it. The executor Classic-arm de-recording is the
paired change (without it every load-time throw doubles).

### 2.7 Diag H2: the plan's "verdict unchanged" is wrong — CDP flips, BiDi is a race

The plan says re-running the M89 diags leaves "H2's
verdict unchanged in the diag's own terms". It does not:

- **CDP diag: H2 `proven` → `eliminated`.** The local timer
  throw now arrives as an `exceptionThrown` event
  (`exceptionEvents: ["Uncaught"]`, marker `fired`).
  That flip IS the M96 success criterion at the diag level
  — the plan's reasoning ("M95 fixed the bundle throw")
  was about H1's live case, not H2's local timer throw.
- **BiDi diag: H2 stays `proven` — a snapshot race in the
  diag script, not a surfacing failure.** The diag reads
  `pageErrors` synchronously right after the marker
  evaluate resolves, but the `pageerror` event is sent
  after the evaluate response — it has not landed yet.
  Proven by `~/workspace/m96-logs/probe-bidi-h2-race.mjs`
  (same flow + 500 ms sleep): `immediate: []`,
  `afterWait: ["Error: timer-boom (script:0:1:84)..."]`.
  The CDP diag's flip was the same race landing the other
  way (response + extra frames coalesced in one flush).
  The diag scripts were NOT touched (plan non-goal); the
  gate scripts sleep 300 ms after each command before
  asserting, which is the correct pattern.
- H1 stays `eliminated` on both diags (React still never
  commits — the H1 stall, open, not M96 scope); H3/H5
  `eliminated`; H4 `inconclusive` (CDP: bundle loads,
  never mounts; BiDi: a transient `SendRequest` I/O error
  on the /h4 fixture navigate — the same transient the
  diag already retries on /h2; not an M96 signal).

### 2.8 BiDi case (d): Puppeteer cannot drive it (pre-existing limitation)

The plan's case (d) for BiDi is `addScriptToEvaluateOnNew
Document` `runImmediately`. Over BiDi the equivalent is
`page.evaluateOnNewDocument` → `script.addPreloadScript` —
but Puppeteer 25.16 ALWAYS sends `contexts: [contextId]`,
and Veyra's `addPreloadScript` honestly rejects any
`contexts` scoping (`dispatch.rs:2200`: "preload scripts
are global in Veyra (no per-context scoping)",
`unsupported operation`). So the Puppeteer path can never
succeed against Veyra today — pre-existing, not M96. The
BiDi gate covers (d) in its raw half instead: raw
`script.addPreloadScript` without `contexts` registers,
the next load throws, `removePreloadScript` removes it,
and the following load is clean. The CDP gate covers
`runImmediately: true` directly.

### 2.9 BiDi evaluate rejection carries no message (pre-existing, §8 shape)

`page.evaluate("throw ...")` over BiDi rejects, but the
Error's message is EMPTY: the BiDi result's
`exceptionDetails` is `text: "Uncaught"` with
`exception: {"type": "error"}` (no `description` field
exists on that shape — see `dispatch.rs:877` and
`BIDI_EVALUATION.md` §8), so Puppeteer's
`createEvaluationError` builds `new Error("")`. The real
message arrives ONLY via the `pageerror` — which is
exactly what M96 adds. The BiDi gate asserts rejection
(present) + pageerror message (real), not the rejection
message. No change to the result mapping (plan non-goal).

## 3. Deliberate deviations from Chrome / the spec

- **No `stackTrace` on the BiDi log entry, no stack anywhere.**
  The BiDi spec makes `stackTrace` optional on a
  `JavascriptLogEntry`; Veyra has no stack to report, and
  the plan forbids faking one. Puppeteer builds the
  `pageerror` stack from the message's embedded Boa
  position when present (`(script:0:1:84)` in the probe).
- **No `exceptionDetails` on the BiDi log entry.** The spec's
  log-entry shape has no such field; the message is the
  `text`.
- **CDP `exceptionDetails.exception` has no `value` /
  `objectId`.** Same shape as the pre-existing evaluate
  result mapping (`protocol.rs:347`) — no live error object
  is retained.
- **`exceptionId` is process-wide** (§2.4), not per-target
  as the plan worded it — matching Chrome's fresh-id-per-
  throw and the existing helper.
- **BiDi `type: "javascript"`** (§2.1) — spec compliance,
  correcting the plan.

## 4. Tests

- **Engine** (`crates/veyra-engine-api/tests/exceptions.rs`,
  new, 5 tests): evaluate throw recorded exactly once;
  each evaluate throw is its own recording; awaited
  rejection recorded exactly once; callFunction throw
  recorded exactly once; `script_errors()` is per-document
  (throwing doc → 1, clean doc → 0, second throwing doc →
  only its own 1).
- **Actor** (`crates/veyra-devtools/src/actor.rs` tests
  module, 2 new tests): `script_errors_new_diffs_by_count`
  (throwing evaluate → 1 in the diff; clean evaluate →
  empty; throwing navigate after a throwing evaluate → the
  new error, not an empty tail — the recreation case;
  clean evaluate after → empty) and
  `timer_throw_between_commands_is_delivered` (navigate to
  a timer page, poll with clean evaluates, the between-
  commands throw is delivered exactly once — the watermark
  case).
- **Protocol unit** (`protocol.rs` tests): 
  `exception_url_prefers_the_throwing_script` (external URL
  kept; `"script:0"`, `"<devtools>"`, and no filename fall
  back to the document URL).
- **Gate scripts** (new, join the glob — suite 93 → 95):
  `crates/veyra-devtools/tests/client/cdp-exceptions.mjs`
  (35 assertions: (a) 5, (b) 7, (c) 2, (d) 2, (e) 2, (f) 8,
  (g) 2, (h) 4, (i) 2, console 1) and
  `crates/veyra-bidi/tests/client/puppeteer-exceptions-bidi.mjs`
  (27 assertions: Puppeteer half 15 — (a) 1, (f1) 1, (b) 2,
  (b2) 2, (c) 1, (e) 1, (g) 1, (f2) 6; raw half 12 — (r1) 4,
  (r2) 3, (r3) 1, (d) 4). Both use a local 127.0.0.1
  fixture only (clean / bundle-throw / ext-throw / timer
  pages). The BiDi script's Puppeteer half asserts
  `pageerror`; its raw half (second WebSocket client on the
  same live server — `browser.close()` shuts the server
  down, so the raw half runs before the close) asserts the
  wire shape (`type`, `level`, `text`, `source.realm`,
  `source.context`, integer `timestamp`).
- **Unit suites run:** `veyra-js --lib` 153/153,
  `veyra-devtools --lib` 8/8 (incl. the 2 new actor tests
  + the `exception_url` test), `veyra-engine-api --test
  exceptions` 5/5, `--test todomvc` 2/2 (M89 H2 engine
  proof still green).

## 5. What was NOT built (non-goals, per the plan)

- No stack traces (never faked).
- No change to `script.evaluate` / `callFunction`
  `exceptionDetails` (the BiDi message-less shape in §2.9
  stands).
- No change to `Runtime.consoleAPICalled` or the console
  diff (including its idle-tick hole, §1.2).
- No Playwright `pageerror` synthesis beyond the protocol
  events (Playwright reads them off CDP itself).
- No H1 React concurrent-render stall investigation.
- No diag-script changes (the BiDi diag's H2 snapshot race
  in §2.7 is diag-side; the gates assert with the correct
  drain-then-assert pattern).
- No new channel, no new `TargetEvent` variant, no engine
  API change (the watermark lives in the actor's engine
  thread, not the engine).

## 6. Gate results

### Gate 1 — new scripts + unit tests

- `cdp-exceptions.mjs`: **35/35, exit 0**
  (`~/workspace/m96-logs/gate1-cdp-exceptions.log`).
- `puppeteer-exceptions-bidi.mjs`: **27/27, exit 0**
  (`~/workspace/m96-logs/gate1-bidi-exceptions.log`).
- Unit: `veyra-js --lib` **153/153**,
  `veyra-devtools --lib` **8/8** (incl. the 2 new actor
  tests + the `exception_url` test),
  `veyra-engine-api --test exceptions` **5/5**,
  `--test todomvc` **2/2**.
- M89 diag re-run (non-gate sanity, §2.7): CDP exit 0 —
  H1 `eliminated`, H2 `eliminated` (was `proven`),
  H3/H5 `eliminated`, H4 `inconclusive`. BiDi exit 0 — H1
  `eliminated`, H2 `proven` (diag snapshot race; the
  `probe-bidi-h2-race.mjs` probe shows the pageerror
  arriving within 500 ms of the marker evaluate:
  `immediate: []`,
  `afterWait: ["Error: timer-boom (script:0:1:84)..."]`),
  H3 `eliminated`, H5 `inconclusive`, H4 `inconclusive`
  (transient `SendRequest` I/O error on the /h4 fixture
  navigate — the same transient the diag already retries
  on /h2).

### Gate 2 — battery (builder, 14:15:18–14:44:26 UTC, exit 0)

M95 parent anchors in parentheses:

- default **1423/0** (1415; +8 = the 8 new tests: 5
  engine + 2 actor + 1 protocol unit).
- real-text **1442/1** (1435; the 1 failure is the known
  flake `microbenchmark_split_sane` — timing-sensitive,
  on the standing known-flakes list, untouched by M96
  (layout/text code); isolated re-run **4/4 pass**,
  `~/workspace/m96-logs/flake-rerun.log`).
- no-default **1423/0** (1415; +8).
- stub **52/0** (52, unchanged).
- true-no-default **73/47** (73/47; failure-set diff vs
  M95 **EMPTY**, 47 failures identical).
- fuzz **2000/2000**, slowest 12,832 µs (#0).
- M11 style ✓ + geometry ✓.
- Cross-check **4413/48** (4390/47; +23 passed = 24
  new-test passes − 1 flake, +1 failed = the flake).

### Gate 3 — regressions + raw + gate3 (builder, exit 0 all three)

- Regressions **94/95** (suite grew 93 → 95; the two new
  scripts pass in-suite: `cdp-exceptions` 35/35,
  `puppeteer-exceptions-bidi` 27/27). The one failure is
  `playwright-early-dcl.mjs` — the known title-race flake
  (standing list); isolated re-run exit 0
  (`{"ok":true,"dclMs":3048,"loadMs":3177,"slowCssMs":3000}`,
  `~/workspace/m96-logs/flake-early-dcl-rerun.log`).
- Raw **9/9**.
- Gate 3 **23/23**.
- Modern probes: CDP **11/11** `firstFailure: null`;
  BiDi **10/11** null — `nextjs-org` failed its `goto`
  with `unsupported content type: text/markdown;
  charset=utf-8`, the same transient flake the M95 builder
  saw on CDP (and the M95 parent's re-run did not
  reproduce). Targeted re-check
  (`~/workspace/m96-logs/probe-nextjs-rerun.mjs`):
  nextjs.org loads fine —
  `{"ok":true,"title":"Next.js by Vercel - The React
  Framework","bodyChildren":9}`. Transient, not an M96
  signal.
- Notable side effect, working as intended: the probes now
  REPORT page errors that were previously silent (e.g.
  react.dev `TypeError: not a callable function` and
  `ReferenceError: self is not defined` in the BiDi probe's
  `pageErrors`), without failing any step
  (`firstFailure` still null) — M96 surfaces what M89
  proved was invisible.

## 7. Parent verification (2026-11-19 ~22:01–22:35 WIB)

### 7.1 Builds + Gate 1 (parent, independent)

`cargo build --offline` debug exit 0 + release exit 0.
`cargo check -p veyra-js`: zero warnings. Parent re-runs of
the two new gate scripts on the parent's own debug binary:
CDP **35/35 exit 0**, BiDi **27/27 exit 0**.

Count correction (§4/§6): the builder's BiDi gate log says
"ALL OK (29 assertions)" but the script on disk hardcodes
27, its header breakdown sums to 27, the log itself has
27 lines ending in "OK", and the parent's own run prints
"ALL OK (27 assertions)" with 27 OK lines. The "29" is a
stale hardcoded string from an earlier script version, not
a missing assertion. The true count is 27 — settled by the
parent run, not by the log's final line. (CDP is consistent
everywhere: 35.)

### 7.2 Code reads (parent)

- `runtime.rs`: `errors_staging` pushes at the eval /
  `eval_awaited` / `await_promise_value` / three
  `call_function_on_inner` return paths (6 pushes total),
  drained by the existing `drain_staging` — the recording
  gap (§0.1) is real and the fix is in place.
- `executor.rs`: the Classic arm now carries the M96
  comment ("`runtime.eval` already recorded the throw …
  recording it here too would double it") and only pushes
  to `outcome.errors`; the two remaining
  `record_script_error` calls are the cap-skip arm and the
  Module arm — exactly as §1.1 claims.
- `actor.rs`: `script_errors_new` (:1596), per-tab
  `errors_delivered` watermark in `engine_thread_main`,
  threaded through all 5 call paths, dropped on
  `CloseTarget`; `NavigateReply`/`EvaluateOutcome` carry
  `script_errors_new` next to `console_new`.
- `dispatch.rs`: `errors_to_log_events` (:1069) wired at
  all 6 console sites. `server.rs`:
  `exception_event_texts` (:1343) wired at all 6 console
  sites. `protocol.rs`: `exception_url` (:352) + unit
  test; `NEXT_EXCEPTION_ID` (:366) is process-wide.
- `runtime_enabled` is set at server.rs:3291/:3298 and
  never read anywhere (grep) — §2.5 confirmed.
- The "javascript" correction (§2.1) is verified against
  the vendored client itself:
  `isJavaScriptLogEntry` (`util.js:68`) is
  `type === 'javascript'`, and `pageerror` firing in the
  parent's own BiDi gate run is the live proof.

### 7.3 Gate 2 — battery (parent, full clean run 22:03:13–22:14:02 WIB, exit 0)

Default **1423/0**, real-text **1443/0**, no-default
**1423/0**, stub **52/0**, TND **73/47** (failure-set diff
vs M95 **EMPTY**), fuzz **2000/2000** (slowest 32,027 µs
#0), M11 style ✓✓ + geometry ✓✓, cross-check
**4414/47**. One better than the builder (4413/48): the
builder's real-text flake `microbenchmark_split_sane` did
NOT reproduce in the parent run (1443 passed, 0 failed),
so the parent battery is fully clean. The +8 vs M95 is
exactly the 8 new tests (5 engine + 2 actor + 1 protocol).

### 7.4 Gate 3 — regressions / raw / gate3 / probes (parent, exit 0 all three)

Regressions **95/95**, raw **9/9**, Gate 3 **23/23**.
Modern probes **11/11 firstFailure null BOTH drivers**
(the builder's BiDi nextjs.org `text/markdown` flake did
NOT reproduce). Old probe **3/3 null in-suite** —
Wikipedia goto 8,943 ms, screenshot 9,672 ms PASSED on
debug, no proof run needed. New gates inside the suite:
CDP 35/35, BiDi 27/27. Cleaner than the builder (94/95):
the `playwright-early-dcl` title-race flake did not
reproduce in the parent run.

### 7.5 Diag re-runs (parent, both exit 0)

- **CDP: H2 `proven` → `eliminated` — the flip is real.**
  Local `exceptionEvents: ["Uncaught"]`, marker `fired`.
  This is the M96 success criterion at the diag level,
  confirmed on the parent's own run. H1 eliminated
  (still no mount — the stall, unchanged), H3/H5
  eliminated, H4 inconclusive.
- **BiDi: H2 stays `proven` — and the parent agrees it is
  the diag's snapshot race, not a surfacing failure.**
  The parent's own BiDi diag shows the same shape
  (`pageErrors: []` right after the marker evaluate), and
  the builder's race probe
  (`m96-logs/probe-bidi-h2-race.mjs`, log verified by the
  parent: `immediate: []`,
  `afterWait: ["Error: timer-boom (script:0:1:84)..."]`)
  proves the `pageerror` lands within 500 ms. The gate
  scripts sleep 300 ms before asserting, which is the
  correct pattern; the diag reads synchronously. H1
  eliminated, H3 eliminated, H5 inconclusive (navigation
  timeout 30 s in the parent run — diag-side, not an M96
  signal), H4 inconclusive (the known `SendRequest`
  transient, same as the builder's run).

### 7.6 Adjudication of the §2 deviations — all ACCEPTED

- **§2.1 "javascript" type:** accepted — the plan was
  wrong, the spec + vendored Puppeteer both say
  `"javascript"`; a `type: "exception"` event would never
  have surfaced as `pageerror`.
- **§2.2 watermark:** accepted — the plan's per-command
  `before` cannot see idle-tick errors (the M89 H2 shape
  itself); the first CDP gate run proved it live (case
  (c) 0 events), and the parent's own CDP gate run now
  passes case (c). The console diff keeps the same hole
  (§1.2) — pre-existing, noted, not smuggled into M96.
- **§2.3 recreation-aware:** accepted — the plan's
  len-comparison loses the error when old = 1, new = 1;
  the actor test pins it and the navigate-always-recreated
  + M57-loader-id signals are reliable.
- **§2.4 process-wide exceptionId:** accepted — reusing
  the existing helper keeps the event and the evaluate
  result mapping in agreement; the gate asserts strictly
  increasing ids.
- **§2.5 runtime_enabled:** accepted as pre-existing —
  verified by grep; changing console gating is out of
  scope.
- **§2.6 recording gap:** accepted — the plan assumed
  `script_errors()` was complete and it was not; without
  the §1.1 change case (b) would have produced a result
  but no event.
- **§2.7 H2 verdict:** the plan's "unchanged" was wrong;
  CDP flips to `eliminated` (confirmed by the parent's
  own diag re-run) and BiDi stays `proven` only as a
  diag snapshot race (confirmed by the race probe).
- **§2.8 BiDi (d) raw-only:** accepted — pre-existing
  `contexts` rejection in `addPreloadScript`; the raw
  half covers the case.
- **§2.9 message-less BiDi rejection:** accepted as
  pre-existing (§8 shape); the message arrives via
  `pageerror`, which is exactly what M96 adds.

### 7.7 Notes on the record

- The probes now REPORT previously-silent page errors
  (react.dev TypeErrors in the BiDi probe's `pageErrors`)
  without failing any step — observed in the builder's
  probe logs and consistent with M96 working as intended.
- No deviations from the plan were found by the parent
  beyond the nine §2 items, all adjudicated above. The
  "29 assertions" slip (§7.1) is the only builder-log
  inaccuracy, and it is a hardcoded string, not a test
  gap.
- H1 (TodoMVC mount) is unchanged by M96 by design —
  the stall investigation remains a separate, named
  follow-up.
