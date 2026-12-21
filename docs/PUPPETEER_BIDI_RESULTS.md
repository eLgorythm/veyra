# Puppeteer via WebDriver BiDi — Results

Automation compatibility audit, testing #2 of 3 (El's order 2026-11-22
02:35–02:36; spec `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/automation-compat-audit-spec-2026-11-22.md`
§2). Run 2026-11-22 ~20:00 WIB. **Re-run 2026-11-29 (after the
M123–M146 arc), plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN.md`,
all logs: `~/workspace/autocompat2-logs-v/`.** **Re-run 4
2026-11-30 (after the M147–M151 arc), plan:
`docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN2.md`, all logs:
`~/workspace/autocompat3-logs-v/`.** **Re-run 5
2026-11-30 (after the M152–M153 arc), plan:
`docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN3.md`, all logs:
`~/workspace/autocompat4-logs-v/`.** **Re-run 6
2026-12-02 (after the M154–M160 arc), plan:
`docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN4.md`, all logs:
`~/workspace/autocompat5-logs-v/`.** Run-2 numbers are kept
below as the previous baseline (a "run 2 → run 3" line per table);
run-3 numbers are the baseline for run 4; run-4 numbers are the
baseline for run 5; run-5 numbers are the baseline for run 6.

## §0. Environment

- Binary: debug `target/debug/veyra`, built `cargo build --offline`
  (exit 0; `build-debug.log`, `build-release.log`). Machine free
  before the build (`pgrep -x cargo` / `pgrep -x rustc` empty).
  Re-run 2026-11-29: debug 4.73 s / release 1.45 s, exit 0,
  incremental, zero recompiles (tree unchanged since M146).
  Re-run 4 2026-11-30: debug 3.00 s / release 0.86 s, exit 0,
  incremental (tree unchanged since M151). Re-run 5
  2026-11-30: debug 2.52 s / release 0.91 s, exit 0,
  incremental (tree unchanged since M153); shas reproduce the
  M153 parent's (debug `4262c2dd…`, release `4945a928…`).
  Re-run 6 2026-12-02: debug 3.06 s / release 1.83 s, exit 0,
  incremental (tree unchanged since M160); shas reproduce the
  M160 preserved binaries exactly (debug `3f9070e2…`, release
  `5332bcac…`).
- Client: puppeteer-core 25.19.0 (M149 pin; run 3 was 25.18.1),
  `puppeteer.connect({ protocol: 'webDriverBiDi' })` against
  `veyra bidi` (loopback, ephemeral port). No CDP anywhere on
  this path; no external Chromium.
- New scripts (all in `crates/veyra-bidi/tests/client/`):
  `autocompat-bidi-path.mjs`, `autocompat-evaluate-origins.mjs`,
  `autocompat-both-live.mjs`, `autocompat-stale-keepalive.mjs`.
- Baseline (run 4): capability-aware re-run 4 (2026-11-30,
  `TEST_RESULTS.md` §12): matrix 176 features / 47 VERIFIED,
  battery 1728/1748/1728/66, regressions 179/179, raw 16/16,
  Gate 3 23/23, smoke 22/22, fuzz 2000/2000, jscompat 78/0/0
  both drivers.
- Baseline (run 5): capability-aware re-run 5 (2026-11-30,
  `TEST_RESULTS.md` §13): matrix 181 features / 50 VERIFIED,
  battery 1761/1781/1761/66, regressions 180/180, raw 16/16,
  Gate 3 23/23, smoke 22/22, fuzz 2000/2000, jscompat 80/0/0
  both drivers. CDP methods **91 / 16 domains** (run 4: 83).
- Baseline (run 6): capability-aware re-run 6 (2026-12-02,
  `TEST_RESULTS.md` §14): matrix 187 features / 57 VERIFIED,
  battery 1821/1841/1821-effective/66, regressions 193/193
  effective, raw 16/16, Gate 3 23/23, smoke 22/22, fuzz
  2000/2000, jscompat 80/0/0 both drivers. CDP methods **91 /
  16 domains** (run 5: 91 — unchanged); BiDi arms **39**.

## §1. Capability results

Script `autocompat-bidi-path.mjs` (`autocompat-bidi-path.log`):
**22/22 checks passed** (run 2: 21/22 — the one failure is now
closed, §3; run 3: 22/22; run 4: 22/22 again, exit 0,
`{"ok":true,"passed":22,"failed":[]}`; run 5: 22/22 again,
exit 0, same summary line; run 6: 22/22 again, exit 0, same
summary line).

| Capability | Result | Evidence |
|---|---|---|
| WebSocket connection | PASS | raw BiDi WS opens; `session.new` succeeds |
| BiDi session creation | PASS | `session.new` + `session.subscribe` + `getTree` (1 blank context at startup) |
| Navigation | PASS | `page.goto` fixture resolves |
| Page title | PASS | `page.title()` = fixture title |
| Page content | PASS | `page.content()` returns the fixture markup (run 2: FAIL — Finding 1, §3) |
| DOM interaction | PASS | evaluate reads `#t`; click updates `#out`; `locateNodes` (css) finds `#t` |
| JavaScript evaluation | PASS | `page.evaluate(() => 1 + 1)` = 2; `script.evaluate` via raw BiDi reads titles |
| Screenshot | PASS | `page.screenshot()` returns bytes; `browsingContext.captureScreenshot` returns data |
| Page lifecycle | PASS | `load` event fired; `goBack` after `pushState` works; 2nd tab appears in `getTree`, closed tab leaves it |
| Browser disconnect | PASS | `browser.close()` stops the server process (exit + port refused) |

Fresh gate re-runs (this audit, not citations):

| Gate | Result | Log |
|---|---|---|
| M122 combined (`puppeteer-combined-bidi-cdp.mjs`) | **13/13** | `gate-m122-combined.log` |
| M120 worker realms BiDi (`puppeteer-worker-realms-bidi.mjs`) | **6/6** (worker listed, evaluate mark 42, destroyed, `pageerror` with stack, `postMessage` echo) | `gate-m120-worker-bidi.log` |
| M155 userContext (`puppeteer-user-context.mjs`, raw WebSocket) | **12/12** | `gate-usercontext.log` |

Regression evidence by citation (re-run 2, `TEST_RESULTS.md` §10.5):
M113 window dispatch 6/6, M114 timer 5/5, M115 run-scripts order 8/8,
M116 first-use tripwire 5/5, M117 session preload 6/6, M118 module
identity 5/5, M119 onload unification 9/9, M121 sync delivery 14/14
(+ raw 14/14), testcap gates 4/4, 6/6, 9/9.

## §2. 11-site regression (BiDi)

Script `puppeteer-modern-probe-bidi.mjs` (`smoke-bidi.log`):
**11/11 sites, every step PASS** (Goto, Load, Title, Body,
Screenshot; `firstFailure: null` everywhere). Run 6 goto times
(run 5 in brackets):

| Site | Goto ms | Load | Title | Body | Screenshot |
|---|---|---|---|---|---|
| example.com | 793 [731] | PASS | PASS | PASS | PASS |
| Wikipedia | 10,097 [8,575] | PASS | PASS | PASS | PASS |
| Hacker News | 2,724 [856] | PASS | PASS | PASS | PASS |
| TodoMVC | 2,737 [2,455] | PASS | PASS | PASS | PASS |
| react.dev | 19,567 [19,015] | PASS | PASS | PASS | PASS |
| vuejs.org | 5,667 [5,441] | PASS | PASS | PASS | PASS |
| angular.dev | 2,278 [2,620] | PASS | PASS | PASS | PASS |
| svelte.dev | 9,773 [9,569] | PASS | PASS | PASS | PASS |
| nextjs.org | 16,820 [14,338] | PASS | PASS | PASS | PASS |
| developer.mozilla.org | 6,788 [5,770] | PASS | PASS | PASS | PASS |
| web.dev | 12,377 [11,989] | PASS | PASS | PASS | PASS |

Run 6 note: both smoke attempts completed whole on the first
try (no restart-kill this run, unlike run 5's BiDi attempt).
Wikipedia goto 10,097 ms is the known live-network slowness;
the page loads fully (`innerText` 109,488, consistent with the
~109k baseline). Heavy sites are slower than run 5 this time
(react.dev 19.6 s vs 19.0 s, nextjs.org 16.8 s vs 14.3 s) —
live variance / host contention; all steps still PASS. No
external failure. (Run 5 note, kept: the first BiDi smoke
attempt was killed mid-run by a service restart — log stopped
at 6/11 sites, todomvc line cut off — no engine failure, no
straggler process; the probe was re-run whole and completed
11/11.)
Note: the BiDi probe log carries one trailing non-site line
(`{"kind":"api-checklist",...}` — CSS.supports, canvas 2d,
iframe, svg spot-checks); it is not a 12th site and is not
counted in the 22 rows.

## §3. Finding 1 — `page.content()` throws (FAIL, run 2) — **CLOSED in run 3**

- **What it was (run 2):** `page.content()` threw an error named
  `"Uncaught"` with an **empty message**
  (`autocompat-bidi-path.log`).
- **Root cause (run 2, proven by isolation probes):**
  puppeteer-core 25.18.1 `Frame.content()` evaluates a function
  that calls `new XMLSerializer().serializeToString(doctype)` and
  reads `document.documentElement.outerHTML`. In Veyra both were
  missing: `XMLSerializer` was `undefined` (no implementation in
  Veyra's engine source), and `document.documentElement.outerHTML`
  was `undefined` (engine `outer_html()` existed at
  `crates/veyra-engine-api/src/lib.rs:6822`, `innerHTML` bound at
  `crates/veyra-js/src/bindings.rs:1926`, but no `outerHTML`
  accessor).
- **Run 3 (M129):** `page.content()` returns the fixture markup;
  the path script is 22/22, exit 0
  (`{"ok":true,"passed":22,"failed":[]}`). **CLOSED.**
- **Run 4 (2026-11-30):** re-confirmed — `PASS (content)
  page.content contains the fixture marker` in the 22/22 path log.
  Stays CLOSED.
- **Run 5 (2026-11-30):** re-confirmed — the same PASS line in
  `autocompat4-bidi-path.err` (the 22 PASS lines live in the
  `.err` file, not the `.log` — the run-4 doc cited the log;
  corrected here). Stays CLOSED.
- **Run 6 (2026-12-02):** re-confirmed — the same PASS line in
  `autocompat5-bidi-path.err` (1 occurrence; 0 in the `.log`).
  Stays CLOSED.
- **Still true (re-confirmed in run 3, §11.5 of the compat doc;
  re-confirmed in run 4, §12.5):**
  BiDi `script.evaluate` exception details carry no message BY
  DESIGN — `crates/veyra-bidi/src/dispatch.rs:1251-1273`
  (`js_error_to_exception_details`: `exception: {"type": "error"}`,
  `text: "Uncaught"`; the message "has nowhere honest to go in
  the spec shape", cf. `BIDI_EVALUATION.md` §8). Raw BiDi probe
  (`autocompat2-exception-asymmetry.mjs`): `throw new
  Error("hello-msg")` returns `exceptionDetails:
  {columnNumber: 6, exception: {type: "error"}, lineNumber: 0,
  text: "Uncaught", url: "about:blank"}` — message and error name
  still lost, but **line/column are now real** (M131; run 2 was
  0,0). The CDP side preserves the message
  (`crates/veyra-devtools/src/protocol.rs:382`,
  `exception.description = err.message`) — a real asymmetry, a
  documented limitation, not a failed check.
- **Note on the matrix:** `TEST_CAPABILITY_MATRIX.md` row 42 ("DOM
  serialization (`outerHTML`/`innerHTML`)", IMPLEMENTED) is the
  Rust-side serialization (`cargo test -p veyra-dom`), not the JS
  properties. The JS properties are now bound too (M129; matrix
  VERIFIED 40 in re-run 3, 47 in re-run 4, 50 in re-run 5).

## §4. Finding 2 — stale keep-alive pool reuse (shared, both paths) — **CLOSED in run 3**

Same-host navigation after an idle gap failed deterministically in
run 2; see `AUTOMATION_COMPATIBILITY.md` §4 for the full finding
(mechanism, repro script `autocompat-stale-keepalive.mjs` 7/7,
source location `crates/veyra-net/src/client.rs:547`). **Run 3
(M123):** the repro script's idle gotos now SUCCEED on both paths
(`FAIL ... goto unexpectedly succeeded`, 5/7 with the 2 "failures"
being the fix — see compat doc §11.3). **CLOSED.** **Run 4
(2026-11-30):** same result — exit 1, 5/7, both "failures" are
the idle gotos succeeding on both paths (see compat doc §12.3).
**Run 5 (2026-11-30):** same result again — exit 1, 5/7, both
"failures" are the idle gotos succeeding on both paths (see
compat doc §13.3). Stays CLOSED. **Run 6 (2026-12-02):** same
result again — exit 1, 5/7, both "failures" are the idle gotos
succeeding on both paths (see compat doc §14.3). Stays CLOSED.
The 11-site smoke is unaffected (each host visited once per
run).

## §5. Verdict: GREEN

**22 of 22 path checks pass** (run 2: 21/22; run 3: 22/22;
run 4: 22/22; run 5: 22/22; run 6: 22/22); the M122 + M120
gates and the M155 userContext gate (12/12, raw WS) are green
fresh; 11/11 sites pass. Both run-2 findings on this path are
closed (page content, stale keep-alive). The BiDi
exception-message asymmetry remains a documented limitation, not
a failed check. The Puppeteer 25.19.0 pin (M149) caused no BiDi
breakage. BiDi arms unchanged at **39** (run 5: 39).
