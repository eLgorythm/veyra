# M89 Plan — TodoMVC diagnosis (React 19.2.5 non-mount)

Diagnosis milestone (M71/M72 precedent: diagnose first, fix only what
is proven and small). The question: why does the React TodoMVC example
at `https://todomvc.com/examples/react/dist` not mount in Veyra —
`.todoapp` exists with 0 children, no `<h1>`, no page errors, no
console errors (M71, confirmed with saved evidence by the parent's
follow-up `diag-parent-todomvc-mount.mjs`, 2026-11-12 00:20: goto
2.988 s, title "TodoMVC: React", innerText 71 chars footer-only,
`app.bundle.js` + `./base.js` present in the page).

Research 2026-11-17/18 (notes in
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-11-17-todomvc-react19-m89.md`
and `research-2026-11-18-puppeteer-25.18-boa-0.22.md`) reframed the
problem. The plan below is built on parent-verified audit findings
(§0), not on the research alone — every §0 claim was re-checked
against the repo on 2026-11-18.

## §0. Audit findings (verified from the repo)

### §0.1 H1's structural basis is REAL: DCL fires before scripts run

`Engine::navigate` (`crates/veyra-engine-api/src/lib.rs:3203`) and
`load_html_impl` (:4414) both call `fire_dom_content_loaded()`
BEFORE `load_subresources()` and `run_scripts()`. The comment at
:4418-4424 says it openly: "Veyra already runs scripts after all
subresources, so its DCL is earlier than Chrome's relative to script
execution regardless." `readyState` becomes `complete` only after
parse + DCL + subresources + scripts (:4434).

Consequence: any probe that does `goto(...,
{ waitUntil: 'domcontentloaded' })` and evaluates immediately
measures the DOM BEFORE `app.bundle.js` has run. That is exactly
what the M71 follow-up did (`~/workspace/m71-logs/diag-followup-bidi.mjs`:
goto domcontentloaded → immediate `title()` / `evaluate()` /
`screenshot()`, NO pageerror/console listeners attached, NO waiting).
The "0 errors after 8 seconds" evidence is one log line
(`diag-react-example-err-out.log`) with NO saved script behind it —
its wait duration and sampling point cannot be recovered. It is not
reproducible evidence.

### §0.2 H2's surfacing gap is REAL: the engine records script errors, neither driver emits them

- `BoaRuntime::record_script_error` (`crates/veyra-js/src/runtime.rs:1202`)
  records timer-callback throws (doc comment :2349-2367, test
  `timers_throwing_callback_records_error_and_engine_lives` at :3482);
  `Engine::script_errors()` (`veyra-engine-api/src/lib.rs:2061`)
  exposes them.
- NOTHING in either driver reads `script_errors`: the only uses in
  the tree are lib.rs:2061 and engine tests (`js.rs`, `layout.rs`,
  `resources.rs`, `modules.rs` — all `assert!(...is_empty())` /
  `len() == 1` checks).
- CDP emits only `Runtime.consoleAPICalled` (server.rs:1293-1317).
  There is NO `Runtime.exceptionThrown` emission anywhere in
  `veyra-devtools` (the only mention is a comment at server.rs:3651).
- BiDi `log.entryAdded` is wired from the engine's console log only
  (`dispatch.rs:8`, subscribe machinery :235); `exceptionDetails`
  exist ONLY for evaluate-time throws (:877-983). A throw during
  `run_scripts` or a timer tick never becomes a BiDi event.

So: if React's initial render throws inside a timer task, Veyra
records it in-engine and both drivers stay silent. That is
consistent with every M71 observation (empty mount, zero reported
errors) and is a live hypothesis, not a proven cause.

### §0.3 H3's gap is REAL as an untested path: external defer has no end-to-end proof

- `collect_scripts_with_sources` (`veyra-js/src/executor.rs:191`)
  DOES handle external defer in code, and has a unit test
  (`collect_scripts_with_sources_joins_external_in_order`, :479)
  that includes a `<script defer src="/deferred.js">`.
- But engine-level tests (`veyra-engine-api/tests/modules.rs`) use
  INLINE defer only (`<script defer>...` writing to `#t`).
- NO gate script in either client dir mentions `defer` at all.
- There is no end-to-end proof that an external defer script
  executes on a real navigation (fetch → join → run in order).

`app.bundle.js` is `<script defer src="app.bundle.js">` in `<head>`
— the exact shape with no end-to-end coverage.

### §0.4 The React 19.2 surface (research, source-checked 17-18 Nov)

- Target is React **19.2.5** (`tastejs/todomvc` master,
  `examples/react/package.json`: `react`/`react-dom` ^19.2.5,
  `react-router-dom` ^7.14.2; webpack 5.106 + Babel
  `@babel/preset-react`). `dist/app.bundle.js` = 236,914 bytes.
- Entry (`src/index.js`, 24 lines):
  `createRoot(document.getElementById("root")).render(<HashRouter><Routes>
  <Route path="*" element={<App />} /></Routes></HashRouter>)`.
- App code uses ONLY `useReducer`/`useState`/`useCallback`/`useMemo`/
  `memo`, `className`, `data-testid`, `hidden`, `checked`,
  `onChange`/`onClick`/`onDoubleClick`/`onBlur`/`onKeyDown`,
  `autoFocus`, `defaultValue`, `htmlFor`. NO inline `style` prop
  anywhere; NO `localStorage` at mount (pure reducer, initial state
  `[]`); NO `classList`/`dataset` in app code.
- Scheduler 0.27.0 (`react-dom@19.2.5/package.json`): fallback
  `setImmediate` → `MessageChannel` → `setTimeout(..., 0)`. Veyra
  has NEITHER `setImmediate` NOR `MessageChannel` (grep `crates/` =
  zero hits) — so the initial render is a `setTimeout(0)` timer
  task. MessageChannel is NOT a blocker (corrects M71 §4.2(i)).
- `className` CLOSED 18 Nov: React 19.2 sets it via the property
  setter (`node.className`, `setValueForProperty` /
  `DOMPropertyOperations.js`); Veyra has the `className` accessor
  (`bindings.rs:3189-3205`) AND `setAttribute` (`bindings.rs:2726`).
  Not a blocker by either path.
- `location.hash` is getter-only, always `""` (`bindings.rs:4018`,
  documented M8 deviation) — but history v5 `createHashHistory`
  reads `window.location.href` + a `popstate` listener, so H5 is
  weak. There is NO `hashchange` event (`form.rs:721` says so
  explicitly).
- `base.js` (`todomvc-common@1.0.5`, read in full) hits
  `document.querySelector('[data-framework]').dataset.framework`
  (:245), `aside.innerHTML`, `insertAdjacentHTML('afterBegin', …)`
  (:298). `.dataset` and `insertAdjacentHTML` do NOT exist in Veyra
  — but only AFTER the `learn.json` XHR completes, i.e. AFTER mount.
  It is a POST-MOUNT failure mode, not the cause. (M81 XHR now lets
  Learn run further than in M71.)

### §0.5 Fixture infrastructure (for the diagnostic tests)

- Gates serve local pages from a node `http.createServer` on
  127.0.0.1 (pattern: `cdp-scroll.mjs:31-70`).
- Engine tests use `TestServer` (`veyra-engine-api/tests/server.rs`,
  used by `resources.rs`: `engine.load_html(&srv.url(...), ...)`).
- The M71 probe scripts (`playwright-modern-probe.mjs`,
  `puppeteer-modern-probe-bidi.mjs`) ARE in the regression glob
  (~10 min live-site time each). Any new live probe script joins
  the glob automatically — see §2.4 for the rule.

## §1. Hypotheses, in test order

- **H1 — the probe measured too early / in the wrong phase (most
  likely, structural).** DCL precedes scripts in Veyra (§0.1); the
  only post-bundle sample is an unrecoverable log line. Test: build
  release, goto `waitUntil: 'load'` (or poll
  `readyState === 'complete'`), listeners attached BEFORE goto, poll
  `.todoapp` children for 30–60 s.
- **H2 — the initial render throws inside a timer task and the
  throw never reaches the driver.** Render = `setTimeout(0)` task
  (§0.4); the engine records it, drivers never emit it (§0.2).
  Test: `setTimeout(() => { throw new Error('timer-boom') }, 0)` on
  a page, check whether a pageerror arrives on BOTH drivers; then
  repeat with the real bundle.
- **H3 — the bundle never executes (external-defer gap).** The join
  exists in code but has no end-to-end proof (§0.3). Test: minimal
  local page with an external defer script that writes a marker.
- **H4 — a Boa gap on some construct in the 237 KB bundle**
  (webpack 5 + Babel). Would throw at eval → pageerror, with the
  same surfacing caveat as H2. Test: load the bundle through the
  local engine / bisect if H1–H3 are eliminated.
- **H5 — (weak) HashRouter at mount.** `useLocation` only reads
  history state (`location.href` + `popstate` listener); nothing
  writes at mount. Test: `createRoot` + a plain component first
  without the router, then add HashRouter second.

## §2. What to build

### §2.1 Diagnostic probe scripts (both drivers, local + live)

New: `crates/veyra-devtools/tests/client/cdp-todomvc-diag.mjs`
(CDP, raw WebSocket on the proven `cdp-scroll.mjs` pattern —
`Target.attachToBrowserTarget` is still unimplemented, so no
Playwright `newCDPSession`) and
`crates/veyra-bidi/tests/client/puppeteer-todomvc-diag-bidi.mjs`
(BiDi via puppeteer-core). Each script runs the H1–H5 tests in
order and prints ONE JSON verdict line per hypothesis
(`{ hypothesis, verdict: "proven"|"eliminated"|"inconclusive",
evidence }`), exit 0 when the run completes — the verdict is data,
not a gate failure. Both scripts:

1. Attach `pageerror` + `console` listeners BEFORE any goto.
2. H1: goto the live example with `waitUntil: 'load'`, poll
   `document.readyState === 'complete'`, then poll `.todoapp`
   children + `h1` presence for 30–60 s. Record the full
   timeline (goto ms, load ms, first non-empty poll).
3. H2: local fixture page with `setTimeout(() => { throw new
   Error('timer-boom') }, 0)`; record whether a pageerror arrives
   (and its text) on this driver within 10 s. Then the same
   check against the live bundle run.
4. H3: local fixture page (served from the script's own
   127.0.0.1 server, `cdp-scroll.mjs` pattern) with
   `<script defer src="/marker.js">` writing a marker +
   a plain inline script writing a second marker; assert
   order + presence after load. (If the marker is absent, H3 is
   proven — stop the H4/H5 live work and go to §2.3.)
5. H5: local fixture with a minimal `createRoot`-style mount?
   NO — Veyra has no React. Instead: a plain page that exercises
   the exact surface HashRouter needs at mount: `location.href`
   read + `popstate` listener registration + `history.pushState`
   round-trip, asserting no throw. (The real router test is the
   live bundle itself; if H1–H3 are eliminated and the bundle
   still does not mount, H5 stays open and H4 takes over.)
6. H4 (only if H1–H3 are eliminated): load the real
   `app.bundle.js` through the LOCAL engine (fetch the bundle
   once, serve it from the fixture server — do not re-download
   per run) and record whether evaluation throws, and if so the
   first error. Bisect only if a throw is found and the
   construct is identifiable from the error + a stack/line.

### §2.2 Engine tests (pure + engine-level, `#[test]`)

- H3 end-to-end: `TestServer` page with an external defer script
  writing a marker + an inline script; `load_html`, assert the
  marker exists AND ordering (inline non-defer before defer).
  This is the test §0.3 says does not exist.
- H2 seam proof at engine level: a page whose timer callback
  throws; after `tick`/drain, assert
  `Engine::script_errors()` is non-empty with the message.
  (The runtime-level test at `runtime.rs:3482` already exists —
  cite it, do not duplicate it.)
- No new engine tests for H1 (it is a probe-methodology fact,
  proven by §0.1 + the live run) or H5 (no React in the tree).

### §2.3 Scope rule — what gets FIXED in M89 and what does not

- **If H3 is proven** (external defer never executes end-to-end):
  FIX IT in M89. It is this milestone's own subject, localized
  to the script-loading path (`executor.rs` join /
  `load_subresources` sources / `run_scripts` ordering). The H3
  local test becomes a permanent regression gate (assert marker +
  order).
- **If H2 is proven** (timer throw recorded in-engine, invisible
  to both drivers): DO NOT build the full exception-event surface
  in M89. Record it as the named follow-up with the exact seam:
  `Engine::script_errors()` → BiDi `log.entryAdded` (type
  `"exception"`) and CDP `Runtime.exceptionThrown`. The H2
  diagnostic stays diagnostic-only (it asserts the negative
  today: no pageerror arrives — that is evidence, not a gate).
- **If H1 is proven** (the app mounts once properly waited for):
  the fix is probe methodology, not the engine. DCL-before-scripts
  STAYS (deliberate M44 deviation, documented at lib.rs:4418).
  The corrected live probe becomes a permanent regression gate
  (assert mount: `.todoapp` children > 0 + `<h1>` present) — see
  §2.4.
- **If H4 is proven** (a Boa gap on a specific construct): report
  the minimal failing construct (bisection result) and name the
  follow-up. Do NOT fix Boa internals inside a diagnosis
  milestone.
- **If H5 is proven**: report it; the fix (if any) is a separate
  decision — `location.hash` / `hashchange` is a documented
  deviation, not a silent gap.

### §2.4 Regression-glob rule (decided by evidence, not by hope)

- The two diagnostic scripts are run STANDALONE first.
- A script joins the regression glob (by living in the client
  dir with a `cdp-` / `puppeteer-` prefix) ONLY if it ends green
  with a stable pass/fail assertion: the H3 local test (if H3
  fixed) or the corrected live mount probe (if H1 proven and the
  app mounts). A live probe in the glob costs ~10 min like the
  M71 probes — acceptable, it is the established pattern.
- If the diagnosis ends with an engine gap needing its own
  milestone (H2 surfacing, H4 Boa construct), the probes stay
  diagnostic-only and the eval names the follow-up. Do NOT add
  a red or flaky script to the glob to "remember" the gap.

### §2.5 Out of scope (do not touch)

- `MessageChannel` / `setImmediate` implementation (proven NOT
  a blocker, §0.4).
- `classList` / `dataset` / `insertAdjacentHTML` (post-mount
  `base.js` failure mode — real, but a separate milestone; it
  only matters once the app mounts).
- `scroll` events, `Target.attachToBrowserTarget`, Boa version
  changes, Puppeteer pin changes (25.18 notes are for later).
- Shopee/Tokopedia/TikTok/bank — never probe them (standing rule).
  `todomvc.com` is an allowed probe target (M71 precedent).
- No new crates. No changes to the M71 probe scripts themselves
  (their DCL-timing behaviour is the evidence for H1 — leave
  them as the control).

## §3. Gates

- **Gate 1 (diagnostic, both drivers):** `cdp-todomvc-diag.mjs`
  + `puppeteer-todomvc-diag-bidi.mjs` run standalone, exit 0,
  one JSON verdict line per hypothesis H1–H5 with evidence
  (timings, poll timelines, pageerror texts or their absence,
  marker presence/order). The verdicts — not the exit code —
  are the deliverable.
- **Gate 1b (only if §2.3 fixes H3):** the H3 local test runs
  green as a permanent gate in the regression glob (marker +
  order asserted on both drivers).
- **Gate 1c (only if H1 is proven and the app mounts):** the
  corrected live mount probe (listeners before goto,
  `waitUntil: 'load'`, poll to 60 s) asserts mount and joins
  the regression glob.
- **Tests (§2.2):** H3 end-to-end engine test + H2 seam test.
  Unit counts recorded per phase in the battery.

## §4. Battery / regressions expectations

- Battery: M88 baselines + new engine tests × phases; the
  parent recomputes the cross-check from actuals. TND failure
  set diff vs M88 must be empty.
- Regressions: **91/91** if no script joins the glob;
  **92/92** (or 93/93 if both H3-gate and live-mount probe
  join) if §2.4 applies. Raw 9/9, Gate 3 23/23, probes 11/11
  both drivers (the M71 checklist lines are unchanged by this
  milestone unless the app mounts — if it does, note it in the
  eval; the checklist has no TodoMVC-mount key).
- No `cargo build` of a new binary shape; debug + release
  builds before gates, as always.

## §5. Eval

`docs/TODOMVC_EVALUATION.md`, §§1–6 builder, §7 "[Parent fills
in.]". §1 records the design decisions as built (including
which §2.3 branch was taken and why); §5 records every deviation
and every hypothesis verdict with its evidence; §6 lists the
open items (notably: H2 surfacing follow-up if proven, the
post-mount `base.js` `.dataset`/`insertAdjacentHTML` gap, and
whatever H4/H5 leaves open).

## §6. Wrap-up (parent, after verification)

ENGINE_DECISIONS **§96**, ARCHITECTURE **§3.91**, ROADMAP M89
line, COMPATIBILITY "Since M89" clause ONLY if M89 ships a
user-visible behaviour change (H3 fix); if M89 is pure diagnosis,
the COMPATIBILITY entry is a one-line diagnosis note, not a
feature claim. MEMORY.md, GOAL.md, goal entry. Then M90.
