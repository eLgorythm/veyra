# M176 — timer / inline-handler / listener throws via `window.onerror` — Evaluation

Chain item 20. Plan: `docs/M176_PLAN.md`.
Parent audit: 2026-12-08 ~13:30 WIB (repo audit; spec basis HTML
§8.1.4.6 read live 2026-12-08 for M175).
Builder logs: `~/workspace/m176-logs/`. Parent logs: `~/workspace/m176-logs-v/`.

## §1 Goal and scope

M176 closes chain item 20 (M175 finding N2): uncaught throws from
timer callbacks, inline event handlers, `addEventListener` listeners,
`requestAnimationFrame` callbacks, and `queueMicrotask` callbacks are
recorded as script errors but never fire the window `error` event.
Only page-script throws report (executor arms, M128). M175 built the
reporting machinery (real `ErrorEvent`, `dispatch_error_event` core,
bare message, `reportError`); M176 routes the remaining callback
classes into it.

IN: thrown value preserved at the `call_stored_callback` seam
(`error` identity + bare message); one reporting helper used by tick
timers, tick rAF, the `queueMicrotask` job, node `run_phase`
listeners (inline handlers ride this), window `run_window_phase`
listeners (body inline handlers ride this), and merged-walk peer
listeners; script error recorded exactly once; worker realms
record-only (existing `report_worker_errors` propagation surfaces the
throw at the window exactly once); re-entrancy guard pinned (throwing
`onerror`/`error` listener never re-dispatches); interval keeps
firing; dispatch continues after a listener throw.

Deliberately OUT: promise job throws from `drain_jobs` and
`unhandledrejection`; muted errors; §8.1.4.6 step-7.2 worker-object
firing; per-callback source filenames; `toString`/`Symbol.toStringTag`
(M175 A1).

## §2 Audit basis (parent's read, 2026-12-08)

- The seam: `call_stored_callback` (`bindings.rs:1380`) converts the
  Boa error via `boa_error_to_js(&e, None)` — thrown value lost. Every
  caller records in `errors_staging` and continues: tick timers + rAF
  (`runtime.rs` `tick`), `queueMicrotask` GenericJob
  (`bindings.rs:13012`), node `run_phase` (`events.rs:1376`), window
  `run_window_phase` (`events.rs:822`), merged-walk peer
  (`events.rs:227/302`). Inline handlers compile to stored callbacks
  (M106/M109 element, M119 window-targeted), so they ride the listener
  paths — no separate call path exists to fix.
- Dispatch already continues after a listener throw
  (record-and-continue); spec-correct, must not change.
- `report_window_error` (`runtime.rs:2591`) is called ONLY from the
  executor's page-script arms (`executor.rs:436/482`). It takes a host
  `JsValue` thrown and resolves via `host_to_boa`; in-runtime callers
  can enter `call_window_onerror` (`events.rs:579`) directly with the
  Boa value.
- `boa_error_to_js` (`runtime.rs:1843`) parses line/column from Boa's
  formatted message; filename is caller-supplied (`None` at the
  callback seam → document-URL fallback in `call_window_onerror`, the
  M128/M175 D5 rule).
- Worker realms tick timers (`lib.rs:3119`); `report_worker_errors`
  (`lib.rs:3764`) diffs worker `script_errors` and fires
  `call_worker_onerror` once per new error. `HostState.worker_id`
  (`runtime.rs:1572`) is the realm discriminator: reporting helper
  records-only when set, else worker throws would double-report.
- Spec: HTML §8.1.4.6 "report an exception" (verbatim IDL in M175
  eval §2) applies to uncaught exceptions in tasks, microtasks, and
  event handlers; dispatch and later tasks continue. No new API
  surface — M176 is routing.
- Existing pin: `timers_throwing_callback_records_error_and_engine_lives`
  (`runtime.rs:5460`) asserts one script error + engine lives; M176
  must keep both true while adding the window report.

## §3 Builder results

Implementation complete, `cargo check --offline -p veyra-js
-p veyra-engine-api` exit 0 (9 warnings, all pre-existing). Debug +
release `cargo build --offline` exit 0.

- `bindings.rs:1401` `call_stored_callback_thrown`: the
  thrown-preserving seam. Returns `(JsError, Option<BoaValue>)` —
  the thrown value via `err.as_opaque().cloned()` (the M128
  `eval_with_thrown` pattern); host-side failures (missing /
  non-callable stored callback) and native engine errors carry
  `None`, so the report's `error` is `undefined`, never a
  fabricated object. `call_stored_callback` is now a thin wrapper
  discarding the thrown value (only remaining caller: the
  TreeWalker filter, whose exception propagates to its caller by
  design).
- `events.rs:648` `record_and_report_callback_error`: the ONE
  helper. Records the script error in `errors_staging` exactly
  once, returns record-only when `worker_id` is set (D1), else
  reports through `call_window_onerror` (real `ErrorEvent`,
  `cancelable: true`, 5-argument `onerror`, `return true`
  cancels; the M175 `in_error_reporting_mode` guard owns
  re-entrancy).
- Call sites routed (plan §1.2): tick timers + rAF
  (`runtime.rs` `tick`), `queueMicrotask` GenericJob
  (`bindings.rs`), node `run_phase`, window `run_window_phase`,
  merged-walk peer node + window phases (`events.rs`). Inline
  handlers ride the listener walks as audited.
- Call sites routed beyond the plan's list (see §6 N1): the other
  stored-callback dispatchers with the identical
  record-and-continue shape — XHR (2 sites), WebSocket,
  IndexedDB (2), FileReader, AbortSignal, main-realm
  Worker-object listeners, IntersectionObserver,
  MutationObserver delivery — plus inline-handler compile
  failures (node + body sync, thrown `None`). After the change
  no `errors_staging.push(err)` callback site remains in
  `veyra-js` outside the helper itself and the eval paths.
- 3 new Rust tests in `runtime.rs`, all passing:
  `timer_throw_reports_window_error_event_once` (ErrorEvent +
  5-arg identity + recorded once),
  `listener_and_inline_throws_report_and_dispatch_continues`,
  `microtask_throw_reports_and_throwing_onerror_does_not_redispatch`.
  The M128 pin
  `timers_throwing_callback_records_error_and_engine_lives`
  still passes unchanged (one script error, engine lives).

Binaries (saved under `~/workspace/m176-logs/`):
debug `fd6f813ce483a1d7bdac1ae5a26ef1c9cdd59f8c7f3640c8f4e49ff6996534fc`,
release `dddfaa085536b9d2e83a6d51047ba88d9f2ec654a5fff2cee72ec4aff62fd257`.
Both shas reproduced exactly by the verification driver's
touch-forced rebuild (phase 1).

## §4 Gate results

Twin scripts (loopback `http` fixture only, every evaluate
total):
`crates/veyra-bidi/tests/client/puppeteer-timer-handler-error-bidi.mjs`
+
`crates/veyra-devtools/tests/client/playwright-timer-handler-error.mjs`.
16 checks, 12 discriminating + 4 nondiscriminating ([13, 14,
15, 16]). The recorder guards `instanceof ErrorEvent` with
`typeof` (M175 N3).

- BiDi (debug): **12/12 discriminating, 4/4 nondiscriminating,
  16/16 total** (`~/workspace/m176-logs/gate-bidi.log`).
- CDP (debug): **12/12 + 4/4, 16/16** (`gate-cdp.log`).
- BiDi (release): **12/12 + 4/4** (`gate-bidi-release.log`).
- Negative control vs the M175 binary
  (`~/workspace/m176-logs/veyra-debug-m175`): **0/12
  discriminating, 4/4 nondiscriminating, both drivers**
  (`gate-bidi-negctl.log`, `gate-cdp-negctl.log`). Every
  discriminating check fails for the right reason — "no error
  event recorded" / "onerror never called" (check 7 records the
  sibling + parent listeners still running with `errs: []`, so
  dispatch continuation itself is not the discriminator).
- Check 13 adjudication (plan target: worker `setTimeout` throw
  surfaces exactly once): **nondiscriminating**, verified
  empirically — it passes on the M175 binary. The surface point
  is inside the worker, not the page window (see §6 N2): the
  worker's own `error` listener receives exactly one
  `ErrorEvent` with the bare message, and the page window
  records zero error events, on both binaries.
- Check 16 adjudication (one driver `pageerror` per timer
  throw): **nondiscriminating**, verified empirically — exactly
  one `pageerror` on the M175 binary too (the script error was
  already recorded exactly once; M176 adds the window report
  without double-recording). The check pins that M176 does not
  regress it.
- Checks 14/15 nondiscriminating as planned (M128 load-time
  reporting; non-throwing timer fires nothing).

## §5 Battery / regressions / probes

Full verification driver (`~/workspace/m176-logs/run-verification.sh`,
11 phases, all DONE; tally
`~/workspace/m176-logs/builder-verification-tally.txt`). The
driver was killed by a VM restart mid-regressions and resumed
by phase markers (regressions re-ran from the start; the
interrupted run's per-script logs were overwritten by the
resume — the standing battery-resume log-overwrite class).
Binaries rebuilt in phase 1 reproduce both saved shas exactly
(debug `fd6f813c…`, release `dddfaa08…`).

- **Battery:** default **1938 passed / 0 failed** (M175: 1935;
  +3 is the new Rust tests), realtext **1958 / 0** (M175: 1955;
  +3), nodefault **1938 / 0** (M175: 1935; +3), stub **83 / 0**
  (unchanged), true-nodefault **104 passed / 47 failed, exit
  101, failed set IDENTICAL to
  `~/workspace/m160-logs-v/tnd-expected-failures.txt`** (TND is
  a configuration baseline, not a gate), fuzz **2000/2000,
  0 panics** (slowest 2363 µs), m11 hashes unchanged (style +
  geometry exit 0). Cross-check 1938+1958+1938+83+104 = 6021.
  No battery expectation asserted the old no-report behavior —
  none needed updating.
- **Regressions: 246/246, 0 failed** (M175: 244; +2 is the twin
  M176 gate scripts). No regression expectation needed
  updating either.
- **Raw: 17/17. Gate 3: 23/23.**
- **jscompat: BiDi 80/0/0, CDP 80/0/0, cross-path 6/6.**
- **Lib: `veyra-js` 366/366; workspace `--lib` sum 1010,
  0 failed** (M175: 363 / 1007; +3 is the new tests). The m12
  flake did not fire.
- **Matrix: 201 rows, VERIFIED 91** (M175: 200/90; the M176
  row is in both `TEST_CAPABILITY_MATRIX.md` and
  `TEST_CAPABILITY_STATE.json`, statuses agreeing:
  VERIFIED 91, IMPLEMENTED 90, NOT_IMPLEMENTED 15, PARTIAL 3,
  BLOCKED 2).
- **CDP: 92 methods / 16 domains** (unchanged; 109 strings −
  17 events).
- **Previous gates all green:** M153 44/44, M163 13/13, M164
  raw 12 + 2, M165 10/10, M166 14/14, M167 14/14, M168 17/17,
  M169 17/17, M170 28/28, M171 18/18, M172 18/18, M173 15/15 +
  3/3 nondiscriminating, M174 15/15 + 1/1 both drivers, M175
  20/20 + 1/1 both drivers, M128 7/7 both drivers, M120 worker
  gates all ok, cors-fetch 32/32.
- **Probes:** not re-run for M176 (no probe-surface change —
  routing only, no new API; M174 modern-probe numbers stand:
  BiDi 34/36, CDP 33/36, old 2/3).

## §6 Deviations and adjudications

Plan deviations D1–D4 all hold as designed (verified by the
gate):
- **D1 — worker realms record-only.** No in-worker `error`
  dispatch from the helper; the existing `report_worker_errors`
  tick diff surfaces each worker throw at the worker global
  exactly once (gate check 13). §8.1.4.6 step-7.2 worker-object
  firing stays out (M175 D2).
- **D2 — `filename` is the document URL** for timer/handler
  throws (gate check 2 pins it); lineno/colno are numeric
  (Boa's parsed position where available, else 0). No
  per-callback source URL is tracked.
- **D3 — promise job throws do not report** (`drain_jobs` seam
  untouched); `queueMicrotask` host jobs do (gate check 9).
  `unhandledrejection` stays out.
- **D4 — sandbox realms report at their own global**; the
  merged-walk main listeners report in the main realm (the
  helper runs with the peer realm's `ctx`/`state`).

New findings from the build:
- **N1 — the audit's caller list was incomplete.** Beyond the
  plan §1.2 sites, the identical record-and-continue shape
  existed in the XHR (2), WebSocket, IndexedDB (2), FileReader,
  AbortSignal, main-realm Worker-object, IntersectionObserver,
  and MutationObserver dispatchers, plus inline-handler compile
  failures. All are the same spec class ("report an exception"
  for event handlers / observer callbacks), so all were routed
  through the one helper rather than left as known gaps; the
  worker record-only rule covers the in-worker instances of
  these dispatchers automatically. The TreeWalker filter is
  the one deliberate exception: its exception propagates to the
  `nextNode()` caller. Dashboard Temuan, id 112.
- **N2 — plan wording on the worker surface point was wrong.**
  Plan §1.3/§4.13 say the worker throw "surfaces at the window
  onerror"; the code surfaces it at the **worker global**
  (`report_worker_errors` calls `call_worker_onerror` on the
  worker runtime — the M175 gate check 21 pattern), and has
  since M120, including for timer throws via the `tick_js`
  diff. Consequence: gate check 13 is nondiscriminating (it
  pins exactly-once + no page-window double-report on both
  binaries), not discriminating as the plan's target list
  implied. Dashboard Temuan, id 113.
- **N3 — check 16 is nondiscriminating.** One `pageerror` per
  timer throw already held on the M175 binary; the check pins
  that adding the window report did not double-record. See §4.
- **N4 — driver resume overwrote the interrupted regressions
  run's per-script logs** (VM restart mid-regressions; resume
  re-ran the phase from the start). Same standing class as the
  battery-resume log overwrite; the completed run's logs and
  tally are intact.

## §7 Parent verdict

**PASS** (parent, 2026-12-08 ~16:55 WIB). Independent verification
in `~/workspace/m176-logs-v/` (own driver copy, `L=` updated in every
driver, diffs vs builder originals clean; tally
`parent-verification-tally.txt`). Every number below was extracted by
the parent from its own raw logs, not copied from the builder tally.

- **Build:** touch-forced debug + release rebuilds reproduce the
  builder binaries exactly (debug `fd6f813c…`, release `dddfaa08…`).
- **Gate: 12/12 discriminating + 4/4 nondiscriminating = 16/16, both
  drivers. Negctl vs the M175 binary: 0/12 + 4/4, both drivers**,
  every discriminating check failing because no error event was
  recorded. Gates-prev all green (M153 44/44, M163 13/13, M164 raw
  12 + 2, M165 10/10, M166 14/14, M167 14/14, M168 17/17, M169
  17/17, M170 28/28, M171 18/18, M172 18/18, M173 15/15 + 3/3, M174
  15/15 + 1/1 both, M175 20/20 + 1/1 both, M128 7/7 both, M120
  worker ×3, cors-fetch 32/32).
- **Battery:** default **1938/0**, realtext **1958/0**, nodefault
  **1938/0**, stub **83/0**, true-nodefault **104 passed / 47
  expected failures, failed set byte-identical to the canonical
  list** (parent diffed it), fuzz **2000/2000, 0 panics** (slowest
  961 µs parent-measured), M11 hashes unchanged. Cross-check
  1938+1958+1938+83+104 = **6021**.
- **Regressions 246/246, raw 17/17, Gate 3 23/23, jscompat BiDi
  80/0/0 + CDP 80/0/0 + both-path 6/6, lib `veyra-js` 366/366 +
  workspace 1010/0, matrix 201 rows / 91 VERIFIED** (parent counted
  `TEST_CAPABILITY_STATE.json` directly: VERIFIED 91, IMPLEMENTED
  90, NOT_IMPLEMENTED 15, PARTIAL 3, BLOCKED 2), **CDP 92 methods /
  16 domains**. Probes not re-run (routing only, no new API; M174
  numbers stand).
- **Code-read (parent):** `call_stored_callback_thrown`
  (`bindings.rs:1401`) preserves the thrown value via `as_opaque`,
  native errors carry `None`; `record_and_report_callback_error`
  (`events.rs:648`) records exactly once, worker realms record-only,
  else `call_window_onerror`. 20 helper call sites; the remaining
  direct `errors_staging.push` sites are host/native errors
  (missing observer object, entry conversion) and the executor eval
  paths that already report — correctly not routed as callback
  throws.
- **Adjudications:** N1 accepted — the extra dispatchers (XHR,
  WebSocket, IndexedDB, FileReader, AbortSignal, Worker-object,
  IntersectionObserver, MutationObserver, inline-handler compile
  failures) are the same spec class; routing them through the one
  helper is in-scope completion, not scope creep, and the parent
  audit's caller list was simply incomplete. N2 owned — the plan's
  worker surface wording was wrong (worker global since M120, not
  the page window); check 13 is honestly nondiscriminating and pins
  exactly-once. N3/N4 noted as recorded.
- **Deviations D1–D4** stand as designed.

Chain item 20 is closed. Remaining chain: 21 TextEncoder/TextDecoder
(researched 2026-12-08), 22 WebSocket binary frames, 23
iframe/shadow DOM, 24 bfcache, 25 frameset. `document.write` Tier 2
stays parked on El's word.
