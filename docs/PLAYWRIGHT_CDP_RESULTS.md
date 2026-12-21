# Playwright via CDP — Results

Automation compatibility audit, testing #2 of 3 (El's order 2026-11-22
02:35–02:36; spec `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/automation-compat-audit-spec-2026-11-22.md`
§3). Run 2026-11-22 ~20:00 WIB. **Re-run 2026-11-29 (after the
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
  (exit 0). Machine free before the build. Re-run 2026-11-29:
  debug 4.73 s / release 1.45 s, exit 0, incremental, zero
  recompiles (tree unchanged since M146). Re-run 4 2026-11-30:
  debug 3.00 s / release 0.86 s, exit 0, incremental (tree
  unchanged since M151). Re-run 5 2026-11-30: debug 2.52 s /
  release 0.91 s, exit 0, incremental (tree unchanged since
  M153); shas reproduce the M153 parent's (debug `4262c2dd…`,
  release `4945a928…`).
  Re-run 6 2026-12-02: debug 3.06 s / release 1.83 s, exit 0,
  incremental (tree unchanged since M160); shas reproduce the
  M160 preserved binaries exactly (debug `3f9070e2…`, release
  `5332bcac…`).
- Client: playwright-core 1.65.0, `chromium.connectOverCDP()` against
  `veyra devtools` (loopback, ephemeral port). No BiDi `connect()`
  anywhere on this path; no external Chromium.
- New scripts (all in `crates/veyra-devtools/tests/client/` unless
  noted): `autocompat-cdp-path.mjs`;
  `autocompat-evaluate-origins.mjs` and `autocompat-both-live.mjs`
  (in `crates/veyra-bidi/tests/client/`, they need both client
  libraries); `autocompat-stale-keepalive.mjs`.
- Baseline (run 4): capability-aware re-run 4 (2026-11-30,
  `TEST_RESULTS.md` §12): matrix 176 features / 47 VERIFIED,
  battery 1728/1748/1728/66, regressions 179/179, raw 16/16,
  Gate 3 23/23, smoke 22/22, fuzz 2000/2000, jscompat 78/0/0
  both drivers. CDP methods **84 / 15 domains** (run 3: 82).
- Baseline (run 5): capability-aware re-run 5 (2026-11-30,
  `TEST_RESULTS.md` §13): matrix 181 features / 50 VERIFIED,
  battery 1761/1781/1761/66, regressions 180/180, raw 16/16,
  Gate 3 23/23, smoke 22/22, fuzz 2000/2000, jscompat 80/0/0
  both drivers. CDP methods **91 / 16 domains** (run 4: 83) —
  the 8 new `Accessibility` methods (M153).
- Baseline (run 6): capability-aware re-run 6 (2026-12-02,
  `TEST_RESULTS.md` §14): matrix 187 features / 57 VERIFIED,
  battery 1821/1841/1821-effective/66, regressions 193/193
  effective, raw 16/16, Gate 3 23/23, smoke 22/22, fuzz
  2000/2000, jscompat 80/0/0 both drivers. CDP methods **91 /
  16 domains** (run 5: 91 — unchanged, delta zero in every
  domain).

## §1. Capability results

Script `autocompat-cdp-path.mjs` (`autocompat-cdp-path.log`):
**22/22 checks passed** (run 2: 21/22 — the one failure is now
closed, §4; Evaluate is no longer PARTIAL, §2; run 3: 22/22;
run 4: 22/22 again, exit 0,
`{"ok":true,"passed":22,"failed":[]}`; run 5: 22/22 again,
exit 0, same summary line; run 6: 22/22 again, exit 0, same
summary line).

| Capability | Result | Evidence |
|---|---|---|
| CDP endpoint availability | PASS | `/json/version` answers with a browser ws URL; `/json/list` shows 1 blank page at startup |
| WebSocket handshake | PASS | raw WS `Target.getTargets` replies |
| Browser connection | PASS | `chromium.connectOverCDP()` succeeds |
| Browser context | PASS | default context exists; `browser.newContext()` (`Target.createBrowserContext`) works |
| Page creation | PASS | `context.newPage()` creates pages; 2nd page navigates |
| Navigation | PASS | `page.goto` fixture resolves |
| `page.goto()` | PASS | resolves |
| `page.title()` | PASS | fixture title |
| `page.url()` | PASS | fixture URL |
| `page.locator()` | PASS | `locator('#t').textContent()` = `AUDIT-FIXTURE` |
| DOM interaction | PASS | evaluate reads `#t`; click updates `#out` |
| `page.evaluate()` | PASS | all origins resolve (run 2: PARTIAL — Finding 1, §2) |
| `page.screenshot()` | PASS | returns bytes |
| Page lifecycle | PASS | `load` event fired; `reload` keeps the pushed URL; `goBack` does not throw |
| Browser disconnect | PASS | see §1 note: `browser.close()` disconnects (server stays up, correct for an externally-owned browser); raw `Browser.close` stops the server |

Fresh gate re-runs (this audit):

| Gate | Result | Log |
|---|---|---|
| M120 worker realms CDP (`playwright-worker-cdp.mjs`) | **4/4**, no failures | `gate-m120-worker-cdp.log` |
| M148 `Target.attachToBrowserTarget` (`playwright-target-attach-browser.mjs`) | **9/9**, no failures | `gate-m148-attach.log` |
| M153 Accessibility tree (`playwright-ax-tree.mjs`, CDP-only) | **44/44** (37 named checks), no failures | `gate-ax-tree.log` |

Regression evidence by citation (re-run 2, `TEST_RESULTS.md` §10.5):
M120 CDP worker 4/4; CDP gates inside Gate 3 23/23.

**§1 notes (expectations corrected during the audit, not engine bugs):**

- *Reload:* the first version of the script expected `page.url()`
  to return to the fixture root after `reload()` — wrong: reload
  keeps the current URL, and after `pushState('/pushed')` the
  reloaded URL is correctly `.../pushed`. The check was fixed, the
  engine was right.
- *Disconnect:* the first version expected `browser.close()` to
  stop the server — wrong for `connectOverCDP`. Verified in
  isolation: Playwright's `browser.close()` returns in ~7 ms and
  the server stays up; Playwright only sends CDP `Browser.close`
  when gracefully closing a browser it launched
  (`attemptToGracefullyCloseBrowser` in the driver bundle) — a
  `connectOverCDP` browser is externally owned, so close is a
  disconnect. Raw CDP `Browser.close` DOES stop the plain devtools
  server (reply `{id:1,result:{}}`, exit 0 within 10 s; the arm
  is `crates/veyra-devtools/src/server.rs:2382`). Both behaviours
  are now checked separately and both pass.

## §2. Finding 1 — `page.evaluate` HANGS on pre-existing tabs (PARTIAL, run 2) — **CLOSED in run 3**

Script `autocompat-evaluate-origins.mjs`
(`autocompat-evaluate-origins.log`): 10/10 checks, exit 0. Watchdog
20 s per evaluate (unchanged).

| Case | Origin | Run 2 | Run 3 | Run 4 | Run 5 | Run 6 |
|---|---|---|---|---|---|---|
| A | Tab Playwright navigated itself | **ok in 60 ms**, value 2 | ok in 93 ms, value 2 | ok in 42 ms, value 2 | ok in 47 ms, value 2 | ok in 62 ms, value 2 |
| B | Pre-existing blank tab (startup tab) | **HANG** (watchdog 20,004 ms) | ok in 92 ms, value 2 | ok in 44 ms, value 2 | ok in 42 ms, value 2 | ok in 69 ms, value 2 |
| C1 | Tab navigated via BiDi, Playwright connected BEFORE the navigation | **ok in 57 ms**, value 2 | ok in 89 ms, value 2 | ok in 42 ms, value 2 | ok in 42 ms, value 2 | ok in 60 ms, value 2 |
| C2 | Tab navigated via BiDi, Playwright connected AFTER the navigation (2nd `connectOverCDP`) | **HANG** (watchdog 20,001 ms) | ok in 94 ms, value 2 | ok in 45 ms, value 2 | ok in 51 ms, value 2 | ok in 55 ms, value 2 |
| D | Raw CDP `Runtime.evaluate` on the B tab and on the C tab | **ok, value 2, both** | ok, value 2, both | ok, value 2, both | ok, value 2, both | ok, value 2, both |
| E | Raw BiDi `script.evaluate` on the Playwright-navigated tab | **ok, title read** | ok, title read | ok, title read | ok, title read | ok, title read |

**What it was (run 2):** the M122 finding refined — the hang was
about MISSED frame events, not about which protocol navigated
(C1 proved it: connected before the navigation → resolves). The
gap was Playwright's client-side frame tracker vs Veyra's CDP
event stream for late-attached tabs (no `frameNavigated` /
`executionContextCreated` replay on attach).
**Run 3 (M130):** all origins resolve. **CLOSED.** The script's
B/C2 expectations were inverted for the re-run (they asserted the
hang reproduces; the first re-run run recorded B/C2 resolving and
exited 1 on the stale expectations — see compat doc §11.2). No
engine code touched.
**Run 4 (2026-11-30):** 10/10 again, exit 0 — B 44 ms, C2 45 ms
(faster than run 3's 92/94 ms; same host, same run). Stays
CLOSED.
**Run 5 (2026-11-30):** 10/10 again, exit 0 — A 47 ms, B 42 ms,
C1 42 ms, C2 51 ms, D/E ok. Stays CLOSED.
**Run 6 (2026-12-02):** 10/10 again, exit 0 — A 62 ms, B 69 ms,
C1 60 ms, C2 55 ms, D/E ok. Stays CLOSED.

## §3. 11-site regression (CDP)

Script `playwright-modern-probe.mjs` (`smoke-cdp.log`):
**11/11 sites, every step PASS** (Goto, Load, Title, Body,
Screenshot; `firstFailure: null` everywhere). Run 6 goto times
(run 5 in brackets):

| Site | Goto ms | Load | Title | Body | Screenshot |
|---|---|---|---|---|---|
| example.com | 791 [712] | PASS | PASS | PASS | PASS |
| Wikipedia | 10,072 [13,373] | PASS | PASS | PASS | PASS |
| Hacker News | 1,304 [1,434] | PASS | PASS | PASS | PASS |
| TodoMVC | 3,188 [2,657] | PASS | PASS | PASS | PASS |
| react.dev | 19,910 [15,539] | PASS | PASS | PASS | PASS |
| vuejs.org | 5,594 [5,334] | PASS | PASS | PASS | PASS |
| angular.dev | 2,480 [1,816] | PASS | PASS | PASS | PASS |
| svelte.dev | 14,139 [8,503] | PASS | PASS | PASS | PASS |
| nextjs.org | 16,935 [13,478] | PASS | PASS | PASS | PASS |
| developer.mozilla.org | 6,078 [5,048] | PASS | PASS | PASS | PASS |
| web.dev | 13,209 [10,202] | PASS | PASS | PASS | PASS |

Wikipedia goto 10,072 ms is the known live-network slowness; the
page loads fully (`innerText` 109,507, consistent with the ~109k
baseline). Times are within the usual live variance band vs run 5
(react.dev 19.9 s vs 15.5 s, nextjs.org 16.9 s vs 13.5 s); all
steps PASS. Note: goto-DCL alone (10,072 ms) already sits at the
10 s `load`-gate budget phase 1 tripped over — the parent decided
after phase 1 to raise the Wikipedia gate timeout from 10 s to
30 s, applied AFTER re-run 6 closes; this audit changes nothing
about the gate.

## §4. Finding 3 — `page.content()` returns `"undefined"` (FAIL, run 2) — **CLOSED in run 3**

- **What it was (run 2):** `page.content()` returned the literal
  string `"undefined"` (`autocompat-cdp-path.log`).
- **Root cause (run 2):** same engine gaps as the BiDi path
  (`PUPPETEER_BIDI_RESULTS.md` §3): `XMLSerializer` was not
  implemented in Veyra's JS runtime (no binding in the engine
  source) and `document.documentElement.outerHTML` was `undefined`
  (no JS accessor; engine `outer_html()` exists at
  `crates/veyra-engine-api/src/lib.rs:6822`, `innerHTML` is bound
  at `crates/veyra-js/src/bindings.rs:1926`). Playwright's
  `content()` reads `outerHTML` without serializing the doctype,
  so it returned `"undefined"` instead of throwing — a different
  failure mode from the BiDi path (throw), same root causes.
- **Run 3 (M129):** `page.content()` returns the fixture markup;
  the path script is 22/22, exit 0
  (`{"ok":true,"passed":22,"failed":[]}`). **CLOSED.**
- **Run 4 (2026-11-30):** re-confirmed — `PASS (content)
  page.content contains the fixture marker` in the 22/22 path
  log. Stays CLOSED.
- **Run 5 (2026-11-30):** re-confirmed — the same PASS line in
  `autocompat4-cdp-path.err` (the 22 PASS lines live in the
  `.err` file, not the `.log` — the run-4 doc cited the log;
  corrected here). Stays CLOSED.
- **Run 6 (2026-12-02):** re-confirmed — the same PASS line in
  `autocompat5-cdp-path.err` (1 occurrence; 0 in the `.log`).
  Stays CLOSED.

## §5. Finding 2 — stale keep-alive pool reuse (shared, both paths) — **CLOSED in run 3**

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

## §6. Verdict: GREEN

**22 of 22 path checks pass** (run 2: 21/22; run 3: 22/22;
run 4: 22/22; run 5: 22/22; run 6: 22/22); the M120 CDP worker
gate, the M148 attach gate (9/9) and the M153 Accessibility gate
(44/44) are green fresh; 11/11 sites pass. Both run-2
limitations on this path are closed (Evaluate PARTIAL, Page
content FAIL). The protocol foundation (endpoint, handshake,
`connectOverCDP`, contexts, navigation, DOM, screenshot,
lifecycle, disconnect) works. CDP is **91 methods / 16 domains**
(run 5: 91 — unchanged, delta zero in every domain).
