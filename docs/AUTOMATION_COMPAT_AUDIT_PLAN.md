# AUTOMATION COMPATIBILITY AUDIT PLAN — Puppeteer via BiDi vs Playwright via CDP

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: testing #2 of 3 (El's order 2026-11-22 02:35–02:36, chain M113–M122
DONE). Testing #1 (capability-aware re-run 2) is DONE & parent-verified
2026-11-22 ~19:30 WIB: matrix 152 features / 25 VERIFIED, battery
1564/1584/1564/52, regressions 138/138, raw 14/14, Gate 3 23/23,
smoke 22/22, fuzz 2000/2000. Testing #3 (JS standard compat) runs AFTER
this one, with its own plan — do NOT start it here.

## §0. The spec (El, 2026-11-22 02:33 WIB — binding)

`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/automation-compat-audit-spec-2026-11-22.md`.
Objective: audit and verify the two automation paths SEPARATELY —
Puppeteer through WebDriver BiDi, Playwright through CDP (`chromium.connectOverCDP()`).
No mixing protocols, no cross-protocol fallback, no external Chromium.
Classification: PASS / FAIL / PARTIAL / SKIP / DEFERRED / BLOCKED.
Only implemented features must run; unimplemented is NOT a failure;
never fake results, never disable regression tests. Do NOT change the
implementation before the initial audit + baseline are done; a bug found
is documented (cause, source location, repro steps) BEFORE any fix —
and no fix happens in this task (fixes go to the Veyra parent).
Deliverables: `docs/PUPPETEER_BIDI_RESULTS.md`,
`docs/PLAYWRIGHT_CDP_RESULTS.md`, `docs/AUTOMATION_COMPATIBILITY.md`
(with the spec's §6 comparison table), verdict per path GREEN / YELLOW / RED.

## §1. The M122 context — read this first

M122 shipped `veyra both`: one process, one `EngineActor`, two loopback
listeners, one blank tab. Read `docs/COMBINED_SERVER_EVALUATION.md`
(§2 in full — it is the authority on the hang finding below, and §7 for
the parent-verified gate 13/13). This audit uses `veyra both` for the
same-document comparison the spec wants: the SAME document, driven
through BiDi on one side and CDP on the other, in one process.

**The M122 hang finding (already proven by the Veyra parent — do NOT
re-prove it from scratch, VERIFY it in the audit's own runs):**
Playwright `page.evaluate` HANGS on a tab whose navigation/frame
Playwright never saw — a pre-existing blank tab, or a tab navigated
via BiDi. Proven with a 20 s watchdog against plain `veyra devtools`
and `veyra both`; the same tab navigated by Playwright itself works.
Real CDP gap (frame + execution-context events for late-attached tabs),
NOT a test artifact. In this audit: test BOTH navigation origins
(tab navigated by Playwright vs tab navigated by BiDi vs pre-existing
blank tab) and record the difference per origin. Do NOT silently avoid
the hanging cases (e.g. by always navigating through Playwright first
and calling the path green). For BiDi→CDP reads use raw CDP
`Runtime.evaluate` (which works) and note the difference from
Playwright's `page.evaluate`. If the audit reproduces the hang, it is a
finding with the eval reference — classify Evaluate as PARTIAL/FAIL
for that origin, never as PASS-by-avoidance.

## §2. Baseline the audit stands on (do NOT re-run everything)

- Re-run 2 (2026-11-22): smoke 22/22, regressions 138/138, raw 14/14,
  Gate 3 23/23, battery 1564/1584/1564/52 — see `docs/TEST_RESULTS.md`
  §10. Cite it; do not re-run the full battery or the regression glob
  unless a path-specific failure needs isolation.
- Known external variance: Wikipedia live goto took 12,469–13,985 ms
  today (re-run 2 §10.4); the M44 probe's 10 s gate fails on network
  slowness, not the engine. The 11-site regression in §4 uses the
  smoke scripts' own timeouts — if a site is slow, record the measured
  ms and classify the failure as external when the page loads fine
  with a longer timeout (prove it with one longer-timeout run, as the
  parent did in re-run 2 §10.9).
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §3. Deliverables (in order)

### 3.1 Architecture audit — from SOURCE, both adapters
Verify from code (cite file + symbol): Puppeteer → BiDi adapter →
`EngineActor::start`; Playwright → CDP adapter → the same
`EngineActor::start`; DOM/navigation/history/JS runtime/layout/paint
live once in `veyra-engine-api`; adapters only translate protocol ↔
`EngineCommand` and engine events ↔ protocol messages. Confirm there
is no routing that lets Puppeteer use CDP or Playwright use BiDi
(the two servers are separate adapters; `veyra both` shares the actor,
not the protocol). Note the known asymmetry honestly: BiDi 39 methods
(38 spec + 1 extension `createRealm`) vs CDP's domain surface — count
from the source, do not copy old counts. Write the findings into
`AUTOMATION_COMPATIBILITY.md` §1 (architecture) with the citations.

### 3.2 Puppeteer BiDi path — `docs/PUPPETEER_BIDI_RESULTS.md`
Run (new scripts in `tests/smoke/`, log dir below): WebSocket
connection, BiDi session creation, navigation, page title, page
content, DOM interaction, JS evaluation, screenshot, page lifecycle,
browser disconnect. Include the previously-working Puppeteer surface
as regression evidence: cite re-run 2's BiDi gates (M113–M122 gates
6/6, 5/5, 8/8, 9/9, 6/6, 14/14, 13/13 — `TEST_RESULTS.md` §10.5)
rather than re-running every gate; re-run at least the M122 combined
gate (13/13) fresh against `veyra both` and the M120 worker gate
(6/6 BiDi) since they are the path's newest surface. Classify each
capability per spec §5.

### 3.3 Playwright CDP path — `docs/PLAYWRIGHT_CDP_RESULTS.md`
Run: CDP endpoint availability (`/json/version`, `/json/list`),
WebSocket handshake, `chromium.connectOverCDP()`, browser context,
page creation, navigation, `page.goto()`, `page.title()`, `page.url()`,
`page.locator()`, DOM interaction, `page.evaluate()`, `page.screenshot()`,
page lifecycle, browser disconnect. **Do NOT use `connect()` (BiDi)
for the Playwright path. Do NOT use external Chromium.** Test the
evaluate hang per origin (§1) with a watchdog (20 s, matching the
parent's proof) and record per-origin results. Include the CDP-side
regression evidence by citation (re-run 2 §10.5: M120 CDP worker 4/4,
CDP gates in Gate 3 23/23) and re-run the CDP worker gate fresh.

### 3.4 11-site regression — per protocol, separately
example.com, Wikipedia, Hacker News, TodoMVC, react.dev, vuejs.org,
angular.dev, svelte.dev, nextjs.org, developer.mozilla.org, web.dev.
Per site per protocol: Goto, Load, Title, Body, Screenshot. Use the
existing smoke scripts (`playwright-modern-probe.mjs`,
`puppeteer-modern-probe-bidi.mjs`) where they fit, and add a
`veyra both` same-document variant where the comparison needs it.
Record results per protocol in the two results docs; the comparison
table lives in `AUTOMATION_COMPATIBILITY.md`. Separate external
failures from engine failures (§2).

### 3.5 `docs/AUTOMATION_COMPATIBILITY.md` — the comparison
The spec's §6 table (Capability × Puppeteer BiDi × Playwright CDP):
Connection, Session, Navigation, Title, DOM access, Locator,
Evaluate, Screenshot, Lifecycle, 11-site smoke test — plus the
architecture findings (§3.1), the per-origin evaluate table (§1),
and the hang finding with its eval reference. Verdict per path:
GREEN (all supported required tests pass), YELLOW (partial /
limitations / failures), RED (protocol or automation foundation
not working) — with the verdict justified by the counted results,
not by feel.

## §4. Execution rules

- Log dir: `~/workspace/autocompat-logs-v/` (NEW). New scripts only;
  no edits to existing regression scripts. All long output to log
  files; the report-back is ONE concise message.
- Build FIRST: `export PATH="$HOME/.cargo/bin:$PATH" && cd ~/workspace/veyra &&
  cargo build --offline` (debug + release, the BINARY). Suites run
  SEQUENTIALLY; never start a second cargo run beside a live one.
  Every `muse.exec` is a fresh shell: prefix the PATH export + `cd`
  in the SAME command as every cargo invocation. Keep logs OUT of /tmp.
- No engine changes. No mocks. No cross-protocol fallback, no external
  Chromium, no `connect()` for the Playwright path. If a run goes red,
  report it red with the log evidence; one documented re-run with
  cause is allowed — never silently re-run to green.
- Watchdogs: any evaluate/goto that can hang gets an explicit timeout
  (20 s for the hang probes) so a hang is a measured result, not a
  stuck run. Kill leftover servers after each script.

## §5. Report-back (one message)

Shipped files (with sizes), per-path verdict (GREEN/YELLOW/RED) with
the counted results behind it, the per-origin evaluate table, the
11-site table per protocol, every FAIL/PARTIAL/BLOCKED finding with
its log path + source location + repro steps, and the architecture
finding in one line. No log paste. No claim beyond what ran.
