# M175 — `ErrorEvent` + `DOMException` constructors — Evaluation

Chain item 19. Plan: `docs/M175_PLAN.md`.
Parent audit: 2026-12-08 ~08:00 WIB (repo + live HTML Standard §8.1.4.6
and WebIDL §4.4 text, crawled 2026-12-08 00:56 UTC).
Builder logs: `~/workspace/m175-logs/`. Parent logs: `~/workspace/m175-logs-v/`.

## §1 Goal and scope

M175 closes chain item 19: the two missing error types. `window.onerror`
(M128) dispatches a plain `Event` with the five values set as ordinary
data properties (`events.rs:582` `call_window_onerror`); every
DOMException-named throw in the engine is a plain named `Error` (nine
files, comments saying "no `DOMException` constructor exists yet");
`window.reportError` does not exist; the worker `onerror` path
(`worker_bindings.rs:1452`) dispatches a plain `Event` with only
`message` set.

IN: `ErrorEvent` constructor + `ErrorEventInit` + readonly getters
(`[Exposed=*]`); `window.onerror` dispatches a real `ErrorEvent`
(M128 behavior preserved); `DOMException` constructor + name/message/
code + all 25 legacy constants + name→code table (`[Exposed=*]`,
not an `Error`); one shared `throw_dom_exception` helper and conversion
of every DOMException-named throw site in the nine audited files
(message text preserved verbatim); `window.reportError`; worker
`onerror` event as an `ErrorEvent` (message only).

Deliberately OUT: `PromiseRejectionEvent` / `unhandledrejection`;
muted errors (no cross-origin script distinction); §8.1.4.6 step-7.2
worker-object firing; `DOMException` `stack` + structured-clone
serialization; full worker `errorInfo` propagation; observable
`SecurityError` cross-origin checks.

## §2 Live spec text (parent's read, 2026-12-08)

- HTML §8.1.4.6 `ErrorEvent`: `[Exposed=*] interface ErrorEvent :
  Event { constructor(DOMString type, optional ErrorEventInit
  eventInitDict = {}); readonly attribute DOMString message; readonly
  attribute USVString filename; readonly attribute unsigned long lineno;
  readonly attribute unsigned long colno; readonly attribute any error;
  };` — `error` "must initially be initialized to undefined. Where
  appropriate, it is set to the object representing the error (e.g., the
  exception object in the case of an uncaught exception)."
- HTML §8.1.4.6 report an exception: fire `error` at the global,
  **using `ErrorEvent`**, `cancelable` true, attributes from `errorInfo`;
  muted script → `error` null, `message "Script error."`, `filename ""`,
  `lineno`/`colno` 0; if `notHandled` and the global is a
  `DedicatedWorkerGlobalScope`, fire `error` at the `Worker` object using
  `ErrorEvent`, then re-report with `omitError` true. `reportError(e)`
  reports an exception `e` for `this`.
- `OnErrorEventHandlerNonNull`: `any ((Event or DOMString) event,
  optional DOMString source, optional unsigned long lineno, optional
  unsigned long colno, optional any error)` — the 5-argument call shape
  M128 already implements.
- WebIDL §4.4 `DOMException`: `[Exposed=*, Serializable] interface
  DOMException { constructor(optional DOMString message = "", optional
  DOMString name = "Error"); readonly attribute DOMString name; readonly
  attribute DOMString message; readonly attribute unsigned short code;
  const unsigned short INDEX_SIZE_ERR = 1; ... DATA_CLONE_ERR = 25; };`
  `code` returns "the legacy code indicated in the `DOMException` names
  table for this's name, or 0 if no such entry exists in the table."

## §3 Builder results

Implementation complete, `cargo check --offline -p veyra-js -p veyra-engine-api`
exit 0 (9 warnings, all pre-existing: unused `parent_node` import in
`events.rs`, unused-mut ×4, dead fns in `headers.rs` ×2, dead fields in
`form.rs` / `collection_bindings.rs`). Debug + release `cargo build
--offline` exit 0.

- `bindings.rs`: `dom_exception_code` (25-name legacy table),
  `DOM_EXCEPTION_CONSTANTS`, `is_dom_exception_name` (25 legacy names
  MINUS `SyntaxError`, plus DataError/ConstraintError/VersionError/
  ReadOnlyError/OperationError), `construct_dom_exception` (ctx-only,
  looks up the proto from the realm global `DOMException.prototype` at
  call time, falls back to a named `Error` if the lookup fails),
  `throw_dom_exception`; `named_error` routes DOMException names to a
  real DOMException. `build_error_event_proto` /
  `build_error_event_constructor` / `wrap_error_event_with_values`
  (M169 ProgressEvent pattern); `build_dom_exception_proto` (NOT chained
  to `Error.prototype`; brand-checked getters; `code` computed from
  name) / `build_dom_exception_constructor` (length 0, defaults message
  `""` / name `"Error"`, 25 `*_ERR` constants non-writable / enumerable /
  non-configurable). Installed in `install_globals` (protos in
  `__veyra_refs` as `__error_event_proto` / `__dom_exception_proto`,
  globals `ErrorEvent` + `DOMException`) and `window.reportError`.
- `events.rs`: `call_window_onerror` now builds a real `ErrorEvent`
  via `wrap_error_event_with_values`; dispatch extracted into shared
  `dispatch_error_event` (owns the `in_error_reporting_mode` guard);
  new `report_error_event` (message = arg's string `message` prop else
  ToString(arg); filename = document URL; lineno/colno 0; error = arg).
  New shared `exception_message` helper (see §6 N1).
- `worker_bindings.rs`: `ErrorEvent` + `DOMException` installed in
  `install_worker_globals`; `call_worker_onerror` dispatches an
  `ErrorEvent` with message only (D4).
- `veyra-engine-api/src/lib.rs`: `report_worker_errors` strips the
  recorded message to the bare message via `bare_worker_error_message`
  (see §6 N1).
- Throw-site conversion (mechanical script
  `~/workspace/m175-logs/convert-throw-sites.py`, plus `fix-check1.py`):
  converted ALL DOMException-named throw sites found, including sites
  the plan's audit missed (beyond the nine files) — see §6 for the full
  list. `runtime.rs` has NO production throw site (only the test
  expectation at ~5622). KEPT as pure-JS: `SyntaxError` throws
  everywhere (`bindings.rs:8188` location navigate — M174 gate pins the
  name; `xpath_bindings.rs` parse/evaluate failures), `TypeError` /
  `RangeError` (canvas RangeError ×3, class_list `syntax_error`),
  `idb_origin`'s "no storage hook" TypeError. Stale "no DOMException"
  comments updated in `canvas_bindings.rs`, `crypto_bindings.rs`,
  `indexed_db_bindings.rs`, `indexed_db.rs`, `abort_bindings.rs`,
  `xhr_bindings.rs`, `ws_bindings.rs`.
- IndexedDB's old `"Name: message"` TypeError spelling is gone:
  DOMException `message` is now the bare text, `name` the real name.
  No battery test asserted the old shape (battery green — see §5).
- 4 new Rust tests in `runtime.rs`, all passing:
  `dom_exception_constructor_shape`, `error_event_constructor_shape`,
  `class_list_add_whitespace_throws_dom_exception`,
  `abort_default_reason_is_dom_exception`.
  (`classList.add('')` empty token is a spec JS `SyntaxError`, tested
  and confirmed — not a DOMException.)

Binaries (saved under `~/workspace/m175-logs/`):
debug `8a4e1de21fbfbfe543a7337faa12564ca2c7f7d762d3be7ce4a6916a5b374b65`,
release `e127fc23b9d399b07dfc069125dabacdf419bcaf3ebd00ac93eb4be1f4660b0a`.
Both shas reproduced exactly by the verification driver's rebuild
(phase 1).

## §4 Gate results

Twin scripts (loopback `http` fixture only, every evaluate total):
`crates/veyra-bidi/tests/client/puppeteer-error-event-dom-exception-bidi.mjs`
+
`crates/veyra-devtools/tests/client/playwright-error-event-dom-exception.mjs`.
21 checks, 20 discriminating + 1 nondiscriminating (check 14, the M128
5-arg `window.onerror` call shape, pinned via `includes()` exactly as
the M128 gate does).

- BiDi (debug): **20/20 discriminating, 1/1 nondiscriminating, 21/21
  total** (`~/workspace/m175-logs/gate-bidi.log`).
- CDP (debug): **20/20 discriminating, 1/1 nondiscriminating, 21/21
  total** (`~/workspace/m175-logs/gate-cdp.log`).
- BiDi (release): **20/20 + 1/1** (`gate-bidi-release.log`).
- Negative control vs the M174 binary
  (`~/workspace/m175-logs/veyra-debug-m174`): **0/20 discriminating,
  1/1 nondiscriminating, both drivers** (`gate-bidi-negctl.log`,
  `gate-cdp-negctl.log`). Check 12 on M174 fails for the right reasons:
  `isErrorEvent: false` and the message is Boa's formatted display
  string (`"Error: boom-12 (script:1:1:19)\n at <main> …"`) while
  filename/lineno/colno/error-identity/cancelable all match; check 13
  `defaultPrevented: true` but `isErrorEvent: false`; check 21
  `isErrorEvent: false` with the formatted message; check 15
  `reportError` is not a function. Check 14 passes on M174.
- M128 regression re-check on the new binary (the 5-arg call's first
  argument changed from the formatted display to the bare message):
  **7/7 both drivers** (`m128-bidi-recheck.log`,
  `m128-cdp-recheck.log`).

Gate-trigger correction (see §6 N2): checks 12/13/14 fire via load-time
page-script throws (M128 pattern), NOT via `setTimeout` — a timer
throw never reaches `report_window_error` on either binary.

## §5 Battery / regressions / probes

Full verification driver (`~/workspace/m175-logs/run-verification.sh`,
11 phases, all DONE; tally
`~/workspace/m175-logs/builder-verification-tally.txt`). Binaries
rebuilt in phase 1 reproduce both saved shas exactly (debug
`8a4e1de2…`, release `e127fc23…`).

- **Battery** (final run 03:10–03:22 UTC, after the §6 N4 test
  updates): default **1935 passed / 0 failed** (M174: 1931; +4 is the
  new Rust tests), realtext **1955 / 0** (M174: 1951; +4), nodefault
  **1935 / 0** (M174: 1931; +4), stub **83 / 0** (unchanged),
  true-nodefault **104 passed / 47 failed, exit 101, failed set
  IDENTICAL to `~/workspace/m160-logs-v/tnd-expected-failures.txt`**
  (TND is a configuration baseline, not a gate), fuzz **2000/2000,
  0 panics**, m11 hashes unchanged (style + geometry exit 0). The
  known m12 layout flake did not fire in the final run.
- **Regressions: 244/244, 0 failed** (M174: 242; +2 is the twin M175
  gate scripts). 7 scripts initially failed on the old TypeError
  shape and were updated per the plan rule — see §6 N4.
- **Raw: 17/17. Gate 3: 23/23.**
- **jscompat: BiDi 80/0/0, CDP 80/0/0, cross-path 6/6.**
- **Lib: `veyra-js` 363/363; workspace `--lib` sum 1007, 0 failed**
  (M174: 359 / 1003; +4 is the new tests).
- **Matrix: 200 rows, VERIFIED 90** (M174: 199/89; the M175 row is in
  both `TEST_CAPABILITY_MATRIX.md` and `TEST_CAPABILITY_STATE.json`).
- **CDP: 92 methods / 16 domains** (unchanged).
- **Previous gates all green:** M153 44/44, M163 13/13, M164 raw 12 +
  2, M165 10/10, M166 14/14, M167 14/14, M168 17/17, M169 17/17, M170
  28/28, M171 18/18, M172 18/18, M173 15/15 + 3/3 nondiscriminating,
  M174 15/15 + 1/1 both drivers, M128 7/7 both drivers, M120 worker
  gates all ok, cors-fetch 32/32.
- **Probes:** not re-run for M175 (no probe-surface change; M174
  modern-probe numbers stand: BiDi 34/36, CDP 33/36, old 2/3).

## §6 Deviations and adjudications

Plan deviations D1–D5 all hold as designed (verified by the gate):
- **D1 — no muted errors.** No cross-origin script distinction, no
  `"Script error."` path. No gate check can fire it.
- **D2 — worker errors fire at the window, not at the `Worker` object.**
  The §8.1.4.6 step-7.2 propagation is not built (pre-existing worker
  error structure).
- **D3 — no `DOMException` `stack`, no structured-clone serialization.**
  Not wired; `stack` is implementation-defined.
- **D4 — worker `ErrorEvent` carries only `message`.** Gate check 21
  pins filename `""`, lineno/colno 0, error `undefined`.
- **D5 — `ErrorEvent` `filename` is the document URL for inline
  scripts.** M128's filename rule preserved (gate check 12 pins
  filename = page URL).

New findings from the build (all fixed in-scope, none a deviation from
the plan's intent):
- **N1 — the `window.onerror` message was Boa's formatted display
  string, not the bare message.** `JsError.message` as recorded in
  `script_errors` is Boa's `JsError` display (`"Error: boom
  (url:line:col)\n at <main> …"`); M128 only pinned it via
  `includes()`, so it passed silently. Per WHATWG HTML §8.1.4.6 the
  `ErrorEvent` message (and the 5-arg `onerror` first argument) is the
  bare message. Fix: `events.rs` `exception_message` extracts the bare
  message from the thrown value (string `message` prop, else ToString)
  — used by `call_window_onerror` when a thrown value exists (native
  engine errors with no thrown value fall back to the recorded display
  string) and by `report_error_event` (refactored to the shared
  helper, behavior identical). Worker path: `report_worker_errors`
  (`lib.rs`) maps the recorded message through
  `bare_worker_error_message`, which strips only the exact
  `Name: message (file:line:col)` shape (name ends in `Error`,
  location ends in `:line:col)`); anything else passes through as its
  first line. `script_errors` itself stays formatted for automation
  (M96/CDP `exceptionDetails` untouched). Dashboard Temuan, id 107.
- **N2 — timer/inline-handler throws never reach `report_window_error`.**
  `report_window_error` is called ONLY from the executor's page-script
  arms (`executor.rs:436/482`, "page scripts only"). The gate's first
  draft triggered checks 12/13/14 via `setTimeout` throws and recorded
  nothing on EITHER binary — not a regression, a pre-existing engine
  gap. The gate was corrected to load-time page-script throws (M128
  pattern). Extending error reporting to timers is gap-chain item 20,
  out of M175 scope. Dashboard Temuan, id 108.
- **N3 — negctl recorder artifact.** The gate's error recorder used
  `e instanceof ErrorEvent` unguarded; on the M174 binary (no
  `ErrorEvent` global) the listener threw ReferenceError and no record
  was ever written, so checks 12/13/21 failed for the wrong reason.
  Fixed in the gate (both twins): `typeof ErrorEvent !== 'undefined'
  && e instanceof ErrorEvent`, so the old binary records
  `isErrorEvent: false` and fails on the right conjuncts. Check 14's
  message assertion was likewise changed from exact equality to
  `includes('boom-14')` (M128-style) — the old binary passes the
  formatted display as the first argument, so exact equality would
  wrongly make check 14 discriminating.
- **N4 — battery test expectations updated for the new throw shape
  (plan rule: update the expectation, never revert the conversion).**
  The conversion changed the observable shape of 8 tests in 5 files —
  the old `"Name: message"` TypeError spelling is gone, so anything
  that read the name out of `err.message` or `String(err)` broke:
  `selection.rs` (engine-api tests, 2× `getRangeAt`): the `throws()`
  helper formats `'threw:' + e.constructor.name + ':' + e.message` —
  now `"threw:DOMException:getRangeAt() index out of range"`;
  `indexed_db.rs` `reqErr` helper used `String(r.error)` — a
  DOMException stringifies to `"[object Object]"`, so the helper now
  formats `r.error.name + ': ' + r.error.message` and the two
  expectations dropped the `TypeError: ` prefix
  (`"err:ConstraintError: …"`, `"err:VersionError: …"`);
  `node_dispatch.rs` + `window_events.rs` (redispatch): captured
  `err.message` and asserted it contains `InvalidStateError` — now
  capture `(err instanceof DOMException) + ':' + err.name` and assert
  `"true:InvalidStateError"`; `websocket.rs` (3× InvalidAccessError +
  1× InvalidStateError): same `e.message` → `instanceof` + `e.name`
  change. All 5 binaries re-run green after the fix (selection 26/26,
  indexed_db 16/16, node_dispatch 12/12, window_events 20/20,
  websocket 9/9). No engine behavior was added to satisfy a test —
  in particular no `DOMException` stringifier was invented (the plan
  does not specify one). One stale source comment fixed alongside:
  `selection.rs` "throws the named `TypeError`" → "throws an
  IndexSizeError DOMException (M175)". The same class of update was
  needed in 7 regression gate scripts (found by the regressions phase,
  237/244): `playwright-indexeddb-data-plane.mjs` +
  `puppeteer-indexeddb-data-plane-bidi.mjs` (check 4 expected
  `"TypeError|ConstraintError: …"` — now `"ConstraintError|…"`; check
  10 captured `e.message` — now `e.name + ': ' + e.message`, expected
  string unchanged), `playwright-storage.mjs` + `cdp-storage.mjs` +
  `cdp-indexeddb.mjs` (opaque-origin SecurityError, quota
  QuotaExceededError, lower-version VersionError expectations dropped
  the `TypeError: ` prefix; `cdp-indexeddb.mjs` lower-version now
  formats `r.error.name + ': ' + r.error.message` instead of
  `String(r.error)`), `cdp-xhr.mjs` + `puppeteer-xhr-bidi.mjs` (the
  throws helper pushed `e.message` — now `e.name + ': ' + e.message`,
  so the six `includes()` assertions keep pinning the name). All 7
  re-run green individually before the driver was resumed.
  `ws_bindings.rs` (helpers + 1 dispatchEvent), `file_reader_bindings.rs`
  (loading + dispatchEvent), `worker_bindings.rs` (2 dispatchEvent),
  `selection.rs` (`getRangeAt` IndexSizeError ×2), `bindings.rs`
  (history SecurityError ×3, storage SecurityError ×2, storage
  QuotaExceededError ×2, window dispatchEvent ×2),
  `abort_bindings.rs` (`abort_error` now returns a real DOMException;
  1 dispatchEvent), `indexed_db_bindings.rs` (local `named_error` now
  takes ctx, 88 call sites; `clone_error` takes ctx, 7 sites;
  `idb_origin` takes ctx, 22 sites; request/tx `.error` getters now
  return real DOMException values), `indexed_db.rs:288` comment
  updated. All converted with message text verbatim.
  `check_store_tx` and nested `index_lookup` in
  `indexed_db_bindings.rs` had ctx threaded through (9 + 6 call
  sites). `construct_dom_exception` uses ctx-only global lookup (no
  `state` threading) so no other call-site signatures change.
- **N5 — builder driver bug (not an engine issue): `restore_builder_bins`
  compared the restored M175 binaries against the M174 saved files.**
  When `run-verification.sh` was adapted from M174, the `cp` lines
  were updated to `veyra-*-m175` but the two sha-comparison lines
  still referenced `veyra-debug-m174` / `veyra-release-m174` — so the
  comparison always failed and phase battery "FAILED" twice (02:22 and
  03:09) even though the battery itself was green and the restore had
  worked (verified manually both times: cp + sha = 0, no output, no
  error). Fixed by pointing the comparisons at the m175 files; the
  driver was re-run from the battery phase. Lesson for the next
  milestone: when copying the driver, grep for the OLD milestone number
  in EVERY line, not just the obvious paths.

## §7 Parent verdict

**PASS.** Parent verification (`~/workspace/m175-logs-v/`, driver copied
from the builder's with `L=` updated in all six drivers and diffed —
only the intended lines differ) completed all 11 phases; the parent
tally is `parent-verification-tally.txt` and every number below was
extracted by the parent from its own raw logs, not transcribed from
the builder. A VM restart killed the driver mid-regressions; the
parent watchdog (15m, goal-owned) resumed it in the foreground and
the run completed — the watchdog design held again.

Parent-measured results (builder numbers in parentheses — all equal):
- Build: touch-forced debug + release rebuilds reproduce the builder
  shas exactly (debug `8a4e1de2…`, release `e127fc23…`).
- Gate: BiDi **20/20 discriminating + 1/1 nondiscriminating**, CDP
  **20/20 + 1/1**. Negctl vs the M174 binary **0/20 + 1/1** both
  drivers — the 20 discriminating checks all fail on the old binary,
  check 14 (M128 5-arg shape) passes on both.
- Battery: default **1935/0**, realtext **1955/0**, nodefault
  **1935/0**, stub **83/0**, TND **104 passed / 47 expected
  failures**, failed set byte-identical to the canonical list, fuzz
  **2000/2000** (0 panics, slowest 983 µs), M11 hashes unchanged.
  Cross-check 1935+1955+1935+83+104 = 6012.
- Regressions **244/244**, raw **17/17**, Gate 3 **23/23**, jscompat
  **80/0/0 + 80/0/0 + 6/6**, lib **veyra-js 363/363, workspace
  1007/0**, matrix **200 rows / 90 VERIFIED** (VERIFIED 90,
  IMPLEMENTED 90, NOT_IMPLEMENTED 15, BLOCKED 2, PARTIAL 3 — parent
  counted `TEST_CAPABILITY_STATE.json` directly), CDP **92 methods /
  16 domains** (109 strings − 17 events).
- Gates-prev all green (M153 44/44 … M174 15/15 + 1/1 both drivers,
  M128 7/7 both, M120 worker gates, cors-fetch 32/32).

Parent code-read confirms the §3 account: `dom_exception_code` is the
full 25-name table; `is_dom_exception_name` is the 24 legacy names
minus `SyntaxError` plus the five non-legacy names, with the
`SyntaxError` exclusion documented at the definition;
`construct_dom_exception` looks the prototype up from the realm
global at call time (M169 rule — no `JsObject` captured in any
`make_native` closure in the new code) and falls back to the named
`Error` if the lookup fails, so a throw never fails to build;
`DOMException.prototype` is a plain object, NOT chained to
`Error.prototype`, with brand-checked getters and `code` computed
from `name`; the 25 `*_ERR` constants are non-writable / enumerable /
non-configurable; `ErrorEvent.prototype` chains to `Event.prototype`
with five getter-only accessors; `dispatch_error_event` owns the
re-entrancy guard and sets `cancelable: true`; `window.reportError`
is installed as a global method (length 1) and routes through the
same dispatch core; the worker scope installs both constructors and
`call_worker_onerror` wraps a message-only `ErrorEvent`. Direct
`throw_dom_exception` call sites outside `bindings.rs` are
`selection.rs` only; the rest of the conversion rides the
`named_error` routing and the local helpers, as §6 records.

Adjudications:
- **D1–D5 hold as designed.** No muted errors, worker errors fire at
  the window, no `stack`/structured-clone, worker `ErrorEvent` is
  message-only, inline-script `filename` is the document URL.
- **N1 (formatted display string as the onerror message) — real bug,
  correctly fixed in-scope.** M128 pinned the message via `includes()`
  only, so the formatted string passed silently for 47 milestones;
  §8.1.4.6 wants the bare message. The fix threads the thrown value
  on the window path and strips the exact `Name: message
  (file:line:col)` shape on the worker path. `script_errors` stays
  formatted for automation, so CDP `exceptionDetails` is untouched.
- **N2 (timer throws never reach `report_window_error`) — correctly
  out of scope.** It is gap-chain item 20, pre-existing, not an M175
  regression; the gate correction to load-time throws is the right
  call and is recorded.
- **N3 (negctl recorder artifact) — correct gate fix.** The old
  binary now fails checks 12/13/21 on the right conjuncts
  (`isErrorEvent: false`), which is what a negative control is for.
- **N4 (8 battery tests + 7 regression scripts updated) — plan rule
  followed.** Expectations moved to the new shape, the conversion was
  never reverted, and no stringifier was invented to satisfy a test
  (see A1). The IndexedDB `"Name: message"` TypeError spelling is
  gone engine-wide, which is the milestone working as intended.
- **N5 (driver sha-comparison bug) — lesson recorded.** Grep the old
  milestone number in every line when copying a driver.

Parent findings (follow-ups, none a verdict blocker):
- **A1 — no `DOMException.prototype.toString` / `Symbol.toStringTag`.**
  `String(err)` yields `"[object Object]"` (seen in the N4 IndexedDB
  helper); spec browsers yield `"Name: message"` and
  `"[object DOMException]"`. `ErrorEvent` likewise has no
  `Symbol.toStringTag`. The plan did not scope a stringifier, so this
  is a follow-up, not a defect against the plan.
- **A2 — `reportError` `filename` is the document URL.** Browsers
  typically report `""` with positions 0 for `reportError`; Veyra's
  choice is consistent with D5 but unpinned by the gate (check 15
  pins message + object identity only). Adjudicate and pin in a
  follow-up.
- **A3 — worker `ErrorEvent` is `cancelable: false`.** The spec's
  global firing is `cancelable: true`; the worker path predates M175
  and gate check 21 does not pin it. Follow-up with the step-7.2
  worker-object propagation.
- **A4 — process note: the builder created `builder-tally-verified`
  itself** (11:40:52 WIB, before the parent had checked the tally).
  The marker's contract is parent-created; the parent's own tally
  check afterwards confirmed every number, so the substance held, but
  the next builder brief should restate who creates the marker.
- **A5 — `bare_worker_error_message` is a shape-matching heuristic.**
  It strips only the exact `Name: message (file:line:col)` shape and
  passes anything else through as its first line, so it cannot mangle
  an unrecognized message; the durable fix is threading the thrown
  value through the worker error path (full `errorInfo` propagation,
  already a named follow-up).

Follow-ups carried forward: item 20 (timer/inline-handler throws via
`window.onerror`, N2), `PromiseRejectionEvent` /
`unhandledrejection`, worker-object error propagation (D2/A3),
muted errors, `DOMException` `stack` + structured-clone,
`toString`/`Symbol.toStringTag` (A1), `reportError` filename pin
(A2), full worker `errorInfo` (A5).
