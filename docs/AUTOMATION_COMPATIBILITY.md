# Automation Compatibility — Puppeteer BiDi vs Playwright CDP

Automation compatibility audit, testing #2 of 3 (El's order 2026-11-22
02:35–02:36; spec `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/automation-compat-audit-spec-2026-11-22.md`).
Run 2026-11-22 ~20:00 WIB. Plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN.md`.
Per-path results: `docs/PUPPETEER_BIDI_RESULTS.md`,
`docs/PLAYWRIGHT_CDP_RESULTS.md`. All logs:
`~/workspace/autocompat-logs-v/`.

## §0. Summary

Both automation paths work end to end against the same engine, and
both are **YELLOW** — for different reasons. The BiDi path fails
exactly one required capability (`page.content()` throws); the CDP
path fails one (`page.content()` returns `"undefined"`) and is
PARTIAL on `page.evaluate` for pre-existing tabs. Same-document
cross-protocol reads work in both directions (raw protocol clients),
and the 11-site smoke is 22/22 across both drivers. Two further
findings are engine-wide, not path-specific: a deterministic stale
keep-alive failure after idle (§4), and BiDi exception details
carrying no message (§5).

| Verdict | Path | Counted basis |
|---|---|---|
| **YELLOW** | Puppeteer via BiDi | 21/22 path checks; M122 gate 13/13 + M120 worker 6/6 fresh; 11/11 sites; 1 FAIL (content) |
| **YELLOW** | Playwright via CDP | 21/22 path checks; M120 worker CDP 4/4 fresh; 11/11 sites; 1 FAIL (content) + Evaluate PARTIAL |

## §1. Architecture — from source

Both adapters drive the SAME engine. Verified from code (no
cross-protocol routing exists):

- **One engine.** `EngineActor` is defined in
  `crates/veyra-devtools/src/actor.rs:915` and wraps
  `veyra_engine_api::Engine` (`actor.rs:28`, `Engine::new` at
  `:1964`). DOM, navigation, history, JS runtime, layout, and paint
  live once in `veyra-engine-api`.
- **Both servers start the same actor.** CDP:
  `crates/veyra-devtools/src/server.rs:206` (`start`) and `:254`
  (`start_shared`); BiDi: `crates/veyra-bidi/src/server.rs:388`
  (`start`). (BiDi `:345` is a `#[cfg(test)]` helper only.)
- **The BiDi crate's dependency on the devtools crate is the actor,
  not the protocol.** `crates/veyra-bidi/Cargo.toml:12` depends on
  `veyra-devtools` for `EngineActor`, `TargetEvent`, `TargetInfo`,
  `EvaluateOutcome` (`dispatch.rs:37-38`, `server.rs:62`). The BiDi
  dispatch never constructs a CDP message — the only "CDP" hit in
  `dispatch.rs` outside comments/tests is an error string noting
  BiDi URL patterns are not CDP globs (`:4986`).
- **The devtools crate references BiDi only through engine-actor
  helpers** (`from_bidi: bool` flags; `bidi_disown_worker`,
  `bidi_locate_nodes`, `bidi_disown`, `bidi_node_for_object` in
  `actor.rs`) — no BiDi protocol handling, no routing.
- **`veyra both` is the only crate that sees both servers.**
  `crates/veyra-cli/src/combined.rs` wires
  `DevToolsServer::start_shared` + `BidiServer::start_with_actor`
  with ONE actor and ONE shutdown Sender. It shares the actor, not
  the protocol.
- **Method surface, counted from the dispatch code (not copied):**
  BiDi **39 command arms** — session 5, browser 4,
  browsingContext 9, network 9, script 7 (incl. the `createRealm`
  extension; the spec has no such command), input 2, storage 3
  (`crates/veyra-bidi/src/dispatch.rs`, `dispatch()` at `:70`;
  `log.entryAdded` appears only in doc comments, not as an arm).
  CDP **81 distinct methods across 15 domains**, counted as the
  distinct `Domain.Method` strings in the dispatch region
  (`crates/veyra-devtools/src/server.rs:2137-5461`, 94 strings
  minus 13 event names): Page 16, Target 11, DOM 10, Runtime 7,
  Network 6, Emulation 5, Fetch 5, Input 4, Browser 4, Storage 3,
  Audits 2, Inspector 2, Log 2, Performance 2, WebMCP 2. Audits, Inspector,
  Log, Performance, and WebMCP are enable/disable-only stubs
  (one combined arm, `server.rs:4640-4642`). Asymmetry is real and
  honest: BiDi is the deeper automation surface (39 methods, incl.
  network interception + workers); CDP is the broader one (81
  methods, incl. DOM/Runtime/Page depth) with shallower stubs.

## §2. Comparison table (spec §6)

| Capability | Puppeteer BiDi | Playwright CDP |
|---|---|---|
| Connection | PASS (WS + `puppeteer.connect`) | PASS (`/json/version`, `/json/list`, raw WS handshake, `connectOverCDP`) |
| Session | PASS (`session.new`, subscribe, `getTree`) | PASS (default context; `newContext` works) |
| Navigation | PASS | PASS |
| Title | PASS | PASS |
| DOM access | PASS (evaluate, click, `locateNodes`) | PASS (evaluate, click, `locator`) |
| Locator | PASS (`locateNodes` css) | PASS (`page.locator`) |
| Evaluate | PASS (own + BiDi-navigated tabs) | **PARTIAL** (§3: hangs on pre-existing tabs) |
| Screenshot | PASS | PASS |
| Lifecycle | PASS (load event, goBack, tab open/close) | PASS (load event, reload, goBack) |
| 11-site smoke test | PASS (11/11) | PASS (11/11) |
| Page content | **FAIL** (§5) | **FAIL** (§5) |
| Disconnect | PASS (`browser.close` stops the server) | PASS (close disconnects; raw `Browser.close` stops the server) |

## §3. `page.evaluate` per navigation origin (Finding 1)

`autocompat-evaluate-origins.mjs` (`autocompat-evaluate-origins.log`),
10/10 checks, exit 0, against one `veyra both` process. Watchdog
20 s per evaluate.

| Case | Origin | Result |
|---|---|---|
| A | Tab Playwright navigated itself | ok in 60 ms, value 2 |
| B | Pre-existing blank tab (startup tab) | **HANG** (watchdog 20,004 ms) |
| C1 | Tab navigated via BiDi, Playwright connected BEFORE the navigation | ok in 57 ms, value 2 |
| C2 | Tab navigated via BiDi, Playwright connected AFTER the navigation (2nd `connectOverCDP`) | **HANG** (watchdog 20,001 ms) |
| D | Raw CDP `Runtime.evaluate` on the B tab and on the C tab | ok, value 2, both |
| E | Raw BiDi `script.evaluate` on the Playwright-navigated tab | ok, title read |

**What this refines:** M122 (`COMBINED_SERVER_EVALUATION.md` §2)
proved the hang for tabs whose navigation Playwright never saw
(Probe 1 blank tab, Probe 1b plain `devtools`, Probe 2 BiDi-navigated
tab). This audit reproduces B and C2 and adds C1: the hang is about
MISSED frame events, not about which protocol navigated. When
Playwright is connected while the navigation happens, it sees
`frameNavigated` / `executionContextCreated` and `evaluate`
resolves — whoever drove the navigation. When it connects after
the navigation (or the tab predates the connection), it never gets
an execution context for that frame and `evaluate` waits forever
(not covered by Playwright's 30 s action timeout).

**Veyra side:** no server-side fault. The protocol path works (raw
CDP `Runtime.evaluate` returns on the same tabs, case D). The gap
is Playwright's client-side frame tracker vs Veyra's CDP event
stream for late-attached tabs — no `frameNavigated` /
`executionContextCreated` replay on attach. No Veyra source
location to fix on the server side; recorded as a named gap for
the parent. Full detail: `PLAYWRIGHT_CDP_RESULTS.md` §2.

**Repro:** `veyra both` (or plain `veyra devtools`) → tab exists
before Playwright connects → `connectOverCDP` → find the page →
`page.evaluate(() => 1 + 1)` with a 20 s watchdog → never returns.

## §4. Finding 2 — stale keep-alive pool reuse (engine-wide)

**What:** the FIRST navigation to the same host after an idle gap
fails deterministically with `network error: I/O error: client
error (SendRequest)`; a different host works immediately, and the
immediate retry to the same host works.

**Proof** (`autocompat-stale-keepalive.mjs`,
`autocompat-stale-keepalive.log`, 7/7, exit 0; idle gap 25 s):

| Step | BiDi (`veyra both`) | CDP (plain `devtools`) |
|---|---|---|
| goto same host, fresh | ok | ok |
| idle 25 s, goto same host | **SendRequest fail** | **SendRequest fail** |
| goto different host right after | — | ok |
| immediate retry, same host | ok | ok |

**Mechanism (inferred from the evidence + the code):** the
fixture server (Node `http`, default `keepAliveTimeout` 5 s)
closes the idle keep-alive connection; Veyra's hyper-util legacy
client (`crates/veyra-net/src/client.rs:547`,
`Client::builder(TokioExecutor::new()).build(connector)` — NO
`pool_idle_timeout` configured, so the pool holds connections
far past the server-side close) reuses the dead pooled
connection, the send fails, and `send()` has no retry
(`client.request(req).await.map_err(classify_client_error)`).
The failure itself drops the dead connection, which is why the
retry works.

**Prior art — this symptom was known, the mechanism was not:**
the M95/M96-era docs call it a "transient `SendRequest` flake"
(`M95_PLAN.md:115`, `EXCEPTION_SURFACING_EVALUATION.md:308,448,597`
— "the same transient the diag already retries on /h2") and
`NETWORK_FORM_BIDI_EVALUATION.md:389` attributes a parent-run
failure to gate contention. This audit shows it is NOT (only)
transient load contention: it reproduces deterministically on an
idle machine with no cargo running, on both protocols, in
isolation. The "retry in the diag" worked around it without
explaining it.

**Impact:** real-world revisits after idle fail once (then work
on retry). The 11-site smoke is unaffected (each host visited
once per run). Repro steps are the script above; no fix in this
task (fixes go to the Veyra parent).

**How it bit this audit:** `autocompat-evaluate-origins.mjs`
failed twice at a BiDi navigation placed after the 20 s watchdog
gap, before the script was restructured to navigate up front
(both failures in `autocompat-evaluate-origins-rerun.log`).

## §5. Finding 3 — `page.content()` fails on BOTH paths

Same engine gaps, different failure modes per client:

| Path | `page.content()` result |
|---|---|
| Puppeteer BiDi | **throws** — error named `"Uncaught"`, empty message |
| Playwright CDP | **returns the literal string `"undefined"`** |

**Root causes (proven):** `XMLSerializer` is not implemented in
Veyra's JS runtime (no binding in the engine source; the only
occurrences under `crates/` are vendored client libraries in
`node_modules` and this audit's own script comments — corrected
by the parent, §10); `document.documentElement.
outerHTML` is `undefined` (no JS accessor — engine
`outer_html()` exists at `crates/veyra-engine-api/src/lib.rs:6822`,
`innerHTML` is bound at `crates/veyra-js/src/bindings.rs:1926`).
Puppeteer's `Frame.content()` (`api/Frame.js:596`) serializes the
doctype via `XMLSerializer` → throws; Playwright's reads
`outerHTML` only → `"undefined"`. The same markup IS readable via
`evaluate` + `innerHTML` on both paths.

**Related — BiDi exception details carry no message (documented
design, real cost):** raw BiDi `script.evaluate` of `throw new
Error("hello-msg")` returns `exceptionDetails: {text: "Uncaught",
exception: {type: "error"}, lineNumber: 0, columnNumber: 0}` —
message, error name, and position all lost
(`crates/veyra-bidi/src/dispatch.rs:1251-1273`; the message "has
nowhere honest to go in the spec shape", cf.
`BIDI_EVALUATION.md` §8). The CDP side preserves it
(`crates/veyra-devtools/src/protocol.rs:382`,
`exception.description = err.message`). Consequence: the BiDi
`page.content()` failure is undiagnosable from the client side.
Full detail: `PUPPETEER_BIDI_RESULTS.md` §3.

**Matrix note:** `TEST_CAPABILITY_MATRIX.md` row 42 ("DOM
serialization (`outerHTML`/`innerHTML`)", IMPLEMENTED) is the
Rust-side serialization, not the JS properties.

## §6. 11-site smoke test (both protocols)

`smoke-cdp.log` + `smoke-bidi.log`, `smoke-table.md` (generated by
`tests/smoke/probe-to-table.py`): **22/22 PASS** — 11 sites × 2
drivers, every step (Goto, Load, Title, Body, Screenshot) PASS,
`firstFailure: null` everywhere.

| Site | CDP goto ms | BiDi goto ms |
|---|---|---|
| example.com | 665 | 789 |
| Wikipedia | 13,569 | 12,195 |
| Hacker News | 1,903 | 1,626 |
| TodoMVC | 3,334 | 2,973 |
| react.dev | 20,250 | 20,484 |
| vuejs.org | 8,495 | 5,173 |
| angular.dev | 2,963 | 3,161 |
| svelte.dev | 12,285 | 9,710 |
| nextjs.org | 16,683 | 13,935 |
| developer.mozilla.org | 6,812 | 6,486 |
| web.dev | 12,708 | 12,468 |

Wikipedia's ~12–13.5 s goto on both drivers is live-network
slowness (re-run 2 §10.4), not the engine — the page loads fully.
Same-document cross-protocol reads also verified on live sites
(`autocompat-both-live.mjs`, 4/4): example.com and Hacker News
navigated via BiDi read via raw CDP `Runtime.evaluate`, and
navigated via CDP read via raw BiDi `script.evaluate`.

## §7. Regression evidence

- By citation (capability-aware re-run 2, `TEST_RESULTS.md` §10):
  smoke 22/22, regressions 138/138, raw 14/14, Gate 3 23/23,
  battery 1564/1584/1564/52, fuzz 2000/2000.
- Fresh in this audit: M122 combined gate 13/13
  (`gate-m122-combined.log`), M120 worker BiDi 6/6
  (`gate-m120-worker-bidi.log`), M120 worker CDP 4/4
  (`gate-m120-worker-cdp.log`).
- No engine code changed, no mocks, no regression-script edits
  (new scripts only), no cross-protocol fallback, no external
  Chromium, no BiDi `connect()` on the Playwright path.
- Operator notes: one orphaned `veyra both` server (PID 21343)
  from a crashed debug probe (bad URL regex, before the
  `finally` kill) was found by `pgrep` and killed; all audit
  scripts kill their servers in `finally`. Three script
  expectations were corrected during the audit because the
  EXPECTATION was wrong, not the engine (BiDi `getTree` tab
  counts — the startup blank tab counts; CDP `reload` keeps the
  pushed URL; Playwright `browser.close()` on `connectOverCDP`
  is a disconnect, not a server stop) — same class of correction
  as the M112 (8a) gate fix; each is documented in the per-path
  results.

## §8. Verdicts

- **Puppeteer via BiDi: YELLOW.** 21/22 checks, gates green
  fresh, 11/11 sites. Blocked from GREEN by one FAIL: Page
  content (Finding 3).
- **Playwright via CDP: YELLOW.** 21/22 checks, gate green
  fresh, 11/11 sites. Blocked from GREEN by one FAIL (Page
  content, Finding 3) and one PARTIAL (Evaluate on pre-existing
  tabs, Finding 1).
- The protocol foundations on both paths work. The three findings
  are all engine-side gaps with precise locations and repros;
  none is a test artifact.

## §9. Log + script index

Logs (`~/workspace/autocompat-logs-v/`, 14 files):
`build-debug.log`, `build-release.log`,
`autocompat-bidi-path.log`, `autocompat-cdp-path.log`,
`autocompat-evaluate-origins.log`,
`autocompat-evaluate-origins-rerun.log` (superseded run — the
stale-keepalive failure, kept as evidence),
`autocompat-both-live.log`, `autocompat-stale-keepalive.log`,
`gate-m122-combined.log`, `gate-m120-worker-bidi.log`,
`gate-m120-worker-cdp.log`, `smoke-cdp.log`, `smoke-bidi.log`,
`smoke-table.md`.

New scripts (repo convention: beside the client test dirs):
`crates/veyra-bidi/tests/client/autocompat-bidi-path.mjs`,
`autocompat-evaluate-origins.mjs`, `autocompat-both-live.mjs`,
`autocompat-stale-keepalive.mjs`;
`crates/veyra-devtools/tests/client/autocompat-cdp-path.mjs`.

## §10. Parent verification (testing side, 2026-11-22 ~20:00 WIB)

Independent re-checks by the parent agent; the audit's verdicts stand.

- **Files/logs/scripts:** all three docs present at the claimed
  sizes; `~/workspace/autocompat-logs-v/` has 14 files; the 5 new
  scripts exist. No `.rs` under `crates/` modified after the audit
  started (19:35 WIB); no leftover `veyra` server (`pgrep -x veyra`
  empty before and after the parent's own re-run).
- **Evaluate origins:** the log's summary read directly — A ok
  60 ms, B HANG (watchdog 20,004 ms), C1 ok 57 ms, C2 HANG
  (20,001 ms), D raw CDP ok on both tabs, E raw BiDi ok; 10/10.
  The C1 refinement (connected BEFORE the navigation → works) is
  real and is the audit's sharpest addition to the M122 finding.
- **Fresh gates:** combined 13/13
  (`{"ok":true,"passed":13,"failed":[]}`), worker BiDi 6/6 (full
  detail: listed, evaluate mark 42, destroyed, `pageerror` with
  stack, `postMessage` echo), worker CDP 4/4, both-live 4/4.
- **Finding 2 — parent REPRODUCED it independently:**
  `autocompat-stale-keepalive.mjs` re-run by the parent, **7/7,
  exit 0**, on both paths (BiDi + CDP). Log:
  `~/workspace/testcap-verify-v/autocompat-stale-keepalive-rerun.log`.
  Source confirmed from code: no `pool_idle_timeout` /
  `idle_timeout` anywhere in `crates/`; `HyperTransport::new`
  (`client.rs:547`) builds the hyper-util legacy client with no
  pool idle timeout; `send()` has no retry
  (`client.request(req).await.map_err(classify_client_error)`).
  The two "failed" node execs during the audit were this finding
  biting the origins script (SendRequest after the 20 s watchdog
  gap) — accounted for in §4/§7, not a hidden failure.
- **Finding 3 — logs confirm both failure modes:** BiDi
  `page.content()` throws `"Uncaught"` with an empty message;
  CDP returns the literal string `"undefined"`; both paths 21/22
  with content as the single failed check. `outerHTML` unbound
  confirmed (`bindings.rs` has `innerHTML` only;
  `define_accessor(&proto, "innerHTML", …)` at `:1926`); engine
  `outer_html()` exists (`engine-api/lib.rs:6822`). BiDi
  exception-details carry no message by design
  (`dispatch.rs:1251-1273`, `let _ = &err.message;`); CDP
  preserves it (`protocol.rs:382`,
  `"description": err.message`).
- **Architecture counts — verified independently:** CDP dispatch
  region (`server.rs:2137-5461`) has 94 distinct `Domain.Method`
  strings across 15 domains; minus 13 event names = **81 methods**.
- **Smoke:** 22 data rows in `smoke-table.md`;
  `firstFailure: null` on all 22 site × driver rows.
- **Corrections by the parent (wording, not substance):**
  (1) The docs' "XMLSerializer — zero occurrences in `crates/`"
  is literally wrong: 9 occurrences exist, all in vendored client
  libraries (`node_modules` under `crates/*/tests/client/`) plus
  this audit's own script comments. Corrected in place in all
  three docs to "no implementation in Veyra's engine source".
  The behavioral root cause (`new XMLSerializer()` throws in
  Veyra JS) is unaffected. (2) The CDP per-domain breakdown in §1
  omitted Input (4 methods); the printed numbers summed to 77,
  not 81 — Input added in place; the 81 total was already right.
- **Verdict: audit VERIFIED. YELLOW / YELLOW stands.**
  Findings 1–3 are real, with repros and source locations; none
  is a test artifact. Findings go to the Veyra parent for fixes.

## §11. Run 3 — re-run against the M123–M146 baseline (2026-11-29)

Re-run ordered by El (2026-11-28 19:10 WIB) after M146 DONE &
parent-verified. Plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN.md`.
All logs: `~/workspace/autocompat2-logs-v/` (17 files). Baseline:
capability-aware re-run 3 (testing #1, same day): matrix 169
features / 40 VERIFIED, battery 1707/1727/1707/66 effective,
regressions 174/174 effective, raw 16/16, Gate 3 23/23, smoke 22/22,
jscompat 78/0/0 both drivers, CDP 82 methods.

### §11.0 Summary

All three run-2 findings are **CLOSED** — each re-verified with its
own repro, not assumed from the milestone having shipped. Both
paths now pass every check. The only remaining asymmetry is the
documented BiDi exception-message design (§11.5), which no check
requires.

| Verdict | Path | Counted basis |
|---|---|---|
| **GREEN** | Puppeteer via BiDi | 22/22 path checks (run 2: 21/22); M122 gate 13/13 + M120 worker 6/6 fresh; 11/11 sites; 0 FAIL |
| **GREEN** | Playwright via CDP | 22/22 path checks (run 2: 21/22); M120 worker CDP 4/4 fresh; 11/11 sites; 0 FAIL, Evaluate no longer PARTIAL |

### §11.1 Comparison table (spec §6) — run 3

| Capability | Puppeteer BiDi | Playwright CDP |
|---|---|---|
| Connection | PASS | PASS |
| Session | PASS | PASS |
| Navigation | PASS | PASS |
| Title | PASS | PASS |
| DOM access | PASS | PASS |
| Locator | PASS | PASS |
| Evaluate | PASS (all origins resolve — Finding 1 CLOSED, §11.2) | PASS (all origins resolve — Finding 1 CLOSED, §11.2) |
| Screenshot | PASS | PASS |
| Lifecycle | PASS | PASS |
| 11-site smoke test | PASS (11/11) | PASS (11/11) |
| Page content | PASS (Finding 3 CLOSED, §11.4) | PASS (Finding 3 CLOSED, §11.4) |
| Disconnect | PASS | PASS |

### §11.2 Finding 1 — CLOSED: `page.evaluate` on pre-existing tabs resolves

`autocompat-evaluate-origins.mjs`
(`autocompat-evaluate-origins.log`), 10/10, exit 0, against one
`veyra both` process. Watchdog 20 s per evaluate (unchanged).

| Case | Origin | Run 2 | Run 3 |
|---|---|---|---|
| A | Tab Playwright navigated itself | ok in 60 ms, value 2 | ok in 93 ms, value 2 |
| B | Pre-existing blank tab (startup tab) | **HANG** (watchdog 20,004 ms) | ok in 92 ms, value 2 |
| C1 | Tab navigated via BiDi, Playwright connected BEFORE the navigation | ok in 57 ms, value 2 | ok in 89 ms, value 2 |
| C2 | Tab navigated via BiDi, Playwright connected AFTER the navigation (2nd `connectOverCDP`) | **HANG** (watchdog 20,001 ms) | ok in 94 ms, value 2 |
| D | Raw CDP `Runtime.evaluate` on the B tab and on the C tab | ok, value 2, both | ok, value 2, both |
| E | Raw BiDi `script.evaluate` on the Playwright-navigated tab | ok, title read | ok, title read |

**Script fix (allowed by the plan, documented in the script):** the
run-2 script's B and C2 checks asserted the hang reproduces. The
first re-run run recorded exactly that inversion — B and C2 resolved
(92/94 ms) and the script exited 1 on its own stale expectations
(log overwritten by the corrected re-run; the first run's summary
was `passed: 8, failed: [B, C2]`). The B/C2 checks were inverted to
expect resolution, with a note citing M130; the hang is now a
failure, not the expected finding. No engine code touched. M130
closed the gap (frame/context events for late-attached tabs); the
CDP Evaluate cell is PASS, no longer PARTIAL.

### §11.3 Finding 2 — CLOSED: stale keep-alive pool reuse fixed

`autocompat-stale-keepalive.mjs`
(`autocompat-stale-keepalive.log`), idle gap 25 s, both paths.
The script's checks assert the failure reproduces, so a fixed
engine makes the script exit 1 — that exit is the CLOSED evidence,
not a failure: **5/7 passed, the 2 "failures" are the idle gotos
SUCCEEDING** (`FAIL (bidi) goto after 25 s idle fails with
SendRequest: goto unexpectedly succeeded`; same for CDP).
First goto, different-host goto, and immediate retry all still
pass on both paths. M123 closed the root cause (pool idle timeout
/ retry on send). No keep-alive failure was observed anywhere else
in this audit (the origins script's navigations, placed after the
watchdogs in run 2, ran clean this time).

### §11.4 Finding 3 — CLOSED: `page.content()` works on both paths

- BiDi (`autocompat-bidi-path.log`): `{"ok":true,"passed":22,
  "failed":[]}` — `page.content()` returns the fixture markup
  (was: throws bare `"Uncaught"`, run 2 §5).
- CDP (`autocompat-cdp-path.log`): `{"ok":true,"passed":22,
  "failed":[]}` — `page.content()` returns the fixture markup
  (was: the literal string `"undefined"`, run 2 §5).
- M129 closed the root causes (`XMLSerializer` implemented,
  `outerHTML` bound). Same-document cross-protocol reads still
  work in both directions (`autocompat-both-live.log`, 4/4).

### §11.5 BiDi exception details still carry no message (unchanged, by design)

Re-confirmed in this run with a new raw-probe script
(`autocompat2-exception-asymmetry.mjs`,
`autocompat2-exception-asymmetry.log`): `throw new
Error("hello-msg")` via raw BiDi `script.evaluate` returns
`exceptionDetails: {columnNumber: 6, exception: {type: "error"},
lineNumber: 0, text: "Uncaught", url: "about:blank"}` — no message,
no error name. The same throw via raw CDP `Runtime.evaluate`
returns the message:
`exception: {description: "Error: hello-msg (<devtools>:1:7)\n
at <main> (<devtools>:1:7)", subtype: "error", type: "object"}`.
**M131's change is visible: `columnNumber` is 6 on both paths**
(run 2: 0,0 on BiDi) — line/column are now real; the message
asymmetry is unchanged, as the plan predicted. No check requires a
BiDi message, so this does not block GREEN; it remains a
documented debuggability limitation with a real cost (a BiDi-side
failure still cannot be diagnosed from the client).

### §11.6 11-site smoke test (both protocols) — 22/22

`smoke-cdp.log` + `smoke-bidi.log`, `smoke-table.md` (generated by
`tests/smoke/probe-to-table.py`): **22/22 PASS** — 11 sites × 2
drivers, every step PASS, `firstFailure: null` everywhere.

| Site | CDP goto ms | BiDi goto ms |
|---|---|---|
| example.com | 864 | 921 |
| Wikipedia | 13,715 | 14,425 |
| Hacker News | 1,475 | 2,038 |
| TodoMVC | 3,276 | 3,479 |
| react.dev | 32,097 | 32,160 |
| vuejs.org | 8,450 | 8,628 |
| angular.dev | 2,341 | 2,798 |
| svelte.dev | 10,474 | 12,036 |
| nextjs.org | 25,301 | 22,864 |
| developer.mozilla.org | 9,949 | 9,931 |
| web.dev | 18,350 | 18,203 |

Wikipedia goto ~13.7–14.4 s on both drivers is live-network
slowness, not the engine — the page loads fully; `innerText`
109,582 (CDP) / 109,563 (BiDi), consistent with the ~109k
`innerText` baseline (run 1: 109,493 BiDi / 109,512 CDP; testing
#1 this morning: 109,563 / 109,582 — same live page). The 10 s
`load` gate (`playwright-wikipedia.mjs`, regression glob) is
covered by testing #1 this morning (§11.5 there: failed twice at
10 s, 30 s confirmation 13,797 ms, `bodyChars` 146,854 — external
slowness, baseline NOT changed); this audit does not re-baseline
it. react.dev / nextjs.org / web.dev gotos (~18–32 s) are slower
than run 2's (~13–20 s) — live variance, all steps still PASS.

### §11.7 Method recounts (from dispatch code, not claims)

**CDP: 82 methods across 15 domains (run 2: 81).** Counted the
same way as run 2: distinct `Domain.Method` strings in the
dispatch region (`crates/veyra-devtools/src/server.rs:2137-5817`,
`handle_message` through the event-emission code — the region
moved past 5461 as the file grew to 5,936 lines), minus event
names. The region holds **96** distinct strings; the run-2
convention subtracts 14 event names (run 2's 13 + new
`Fetch.authRequired`, M146) = **82**. Per-domain (methods):
Page 16, Target 11, DOM 10, Runtime 7, Network 6, Emulation 5,
Fetch 6, Input 4, Browser 4, Storage 3, Audits 2, Inspector 2,
Log 2, Performance 2, WebMCP 2. Delta vs run 2: Fetch 5 → 6
(`Fetch.continueWithAuth`, M146) — the only change.
**Convention note (parent to confirm):** strictly, the CDP spec
classifies `DOM.setChildNodes` as an event, not a method — it is
emitted, never handled as an incoming call. Run 2's 13-event list
did not include it (their DOM count was 10 = 9 methods + that
event string). By strict classification the total is **81**
(DOM 9), and run 2's strict total would have been 80 — the delta
is +1 method either way (`Fetch.continueWithAuth`). The headline
82 follows run 2's convention for comparability; the strict
count is recorded here, not hidden.

**BiDi: 39 command arms (run 2: 39 — unchanged).** Counted from
the `dispatch()` match (`crates/veyra-bidi/src/dispatch.rs:87-230`):
session 5, browser 4, browsingContext 9, network 9, script 7
(incl. the `createRealm` extension), input 2, storage 3.
(`log.entryAdded` appears only in doc comments / subscription
code, not as an arm — same as run 2.)

### §11.8 Regression evidence

- By citation (capability-aware re-run 3, same day,
  `TEST_RESULTS.md` §11): battery 1707/1727/1707/66 effective,
  regressions 174/174 effective, raw 16/16, Gate 3 23/23,
  fuzz 2000/2000, jscompat 78/0/0 both drivers.
- Fresh in this audit: M122 combined gate 13/13
  (`gate-m122-combined.log`), M120 worker BiDi 6/6
  (`gate-m120-worker-bidi.log`: worker listed, evaluate mark 42,
  destroyed, `pageerror` with stack, `postMessage` echo),
  M120 worker CDP 4/4 (`gate-m120-worker-cdp.log`). The worker
  listing works (M141's starvation-by-silence fix) — the BiDi
  gate lists the worker (`workersListed.count: 1`) without a
  nudge.
- M146 open watch items (parent-side, NOT touched by this audit):
  auth race in `veyra both` mode, `Target.attachToBrowserTarget`,
  M123 retry guard, interception-override end-to-end gate. This
  audit exercised `veyra both` (origins, both-live, asymmetry
  probe) without auth interception, so the combined-mode auth
  race was not probed.
- No engine code changed (no `.rs` under `crates/` modified
  during the audit; build debug 4.73 s / release 1.45 s, exit 0,
  incremental), no mocks, no regression-script edits. One
  script fix, allowed by the plan: the origins script's B/C2
  expectations inverted (§11.2). One probe script added in the
  log dir only (`autocompat2-exception-asymmetry.mjs` — raw WS,
  no client library). Two probe runs failed during the work and
  were fixed as probe bugs, not engine findings: the asymmetry
  probe's first version used a wrong binary path
  (`/home/veyra/...` ENOENT) and a wrong `veyra both` flag set
  (`--port` instead of `--cdp-port 0 --bidi-port 0`); the second
  version parsed the BiDi URL wrong (both URLs match
  `webSocketDebuggerUrl:` — the CDP one carries
  `/devtools/browser/`). One leftover `veyra` server from the
  failed probe run was killed by `pkill`; `pgrep -x veyra` is
  empty at the end of every script run.
- No new findings. No FAIL, no PARTIAL, no BLOCKED in this run.

### §11.9 — Parent verification (2026-11-29 ~12:30 WIB, independent re-checks)

- **Files/logs:** compat doc 29,317 B, BiDi results 7,649 B, CDP
  results 9,031 B, log dir 17 files — all as reported. §§1–10
  intact (§10 still at line 305). §11 + §11.9 present.
- **Headline counts read from the logs:** both path logs end
  `{"ok":true,"passed":22,"failed":[]}` — BiDi 22/22, CDP 22/22.
  Smoke `firstFailure: null` in 11 + 11 rows. Combined gate
  13/13, worker BiDi ok (listed 1, evaluate mark 42, destroyed,
  `pageerror` with stack, `postMessage` echo), worker CDP ok,
  both-live 4/4. Builds exit 0.
- **F1 CLOSED — confirmed:** origins log `passed: 10,
  failed: []`; B "ok in 92ms value=2", C2 "ok in 94ms value=2",
  A 93 ms, C1 89 ms, D/E ok. Evidence note: the first
  (inverted-expectation) run's log was overwritten by the
  corrected re-run; its summary (passed 8, failed [B, C2])
  survives only in §11.2's text, not in a log.
- **F2 CLOSED — confirmed:** keep-alive log
  `{"ok":false,"passed":5,"failed":[(bidi) …,(cdp) …]}` with
  both failures reading "goto unexpectedly succeeded" (2
  occurrences counted). The exit-1-with-5/7 IS the closed
  evidence, and §11.3 interprets it correctly.
- **F3 CLOSED — confirmed:** `PASS (content) page.content
  contains the fixture marker` in both path logs; both
  summaries 22/22.
- **Recounts re-done by the parent from dispatch code:**
  CDP region `server.rs:2137-5817` holds **96** distinct
  `Domain.Method` strings; per-domain strings sum to 96
  (Page 21, Target 16, DOM 10, Runtime 9, Fetch 8, Network 6,
  Emulation 5, Browser 4, Input 4, Storage 3, Audits 2,
  Inspector 2, Log 2, Performance 2, WebMCP 2). 14 events
  subtracted (5 Page + 5 Target + 2 Runtime + 2 Fetch) =
  **82 methods**; Fetch 8 strings = 6 methods (incl.
  `continueWithAuth`) + 2 events (`requestPaused`,
  `authRequired`). The strict note is accurate: `DOM.setChildNodes`
  is an event, so strict is 81 (run 2: 80) — delta +1 either
  way, and the headline follows run 2's convention for
  comparability. BiDi arms re-counted from `dispatch()` 87–230:
  **39** (session 5, browser 4, browsingContext 9, network 9,
  script 7, input 2, storage 3). Both recounts match §11.7.
- **Exception asymmetry re-confirmed** from the raw log JSON:
  BiDi `columnNumber: 6`, no message, `text: "Uncaught"`;
  CDP `columnNumber: 6`, `description: "Error: hello-msg …"`.
  M131 visible on both paths (run 2: 0,0).
- **Smoke Wikipedia:** CDP 13,715 ms / `innerText` 109,582,
  BiDi 14,425 ms / 109,563 — baseline unchanged, correctly
  not re-baselined.
- **Script edit recorded in-script** (origins script lines
  182–184, M130 inversion note); asymmetry probe script lives
  in the log dir only. No engine change (parent check, 12:12
  cutoff); no leftover processes.
- **Verdict: re-run 3 phase 2 VERIFIED. Both paths GREEN.**
  All three run-2 findings CLOSED with their own repros; no new
  findings, no FAIL, no PARTIAL, no BLOCKED.

## §12. Run 4 — re-run against the M147–M151 baseline (2026-11-30)

Re-run ordered by El (2026-11-29) after M151 DONE & parent-verified.
Plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN2.md`. All logs:
`~/workspace/autocompat3-logs-v/` (28 files: one .log + .err per
script, plus builds and the smoke table). Baseline:
capability-aware re-run 4 (testing #1, same day): matrix 176
features / 47 VERIFIED, battery 1728/1748/1728/66, regressions
179/179, raw 16/16, Gate 3 23/23, smoke 22/22, jscompat 78/0/0
both drivers, CDP 84 methods.

### §12.0 Summary

All three run-2 findings stay **CLOSED** — each re-verified with
its own repro, not assumed from the milestones having shipped.
Both paths pass every check again. The only remaining asymmetry
is the documented BiDi exception-message design (§12.5), which
no check requires. The M147–M151 delta landed cleanly on the
automation surface: CDP grew 82 → 84 methods
(`Emulation.setTimezoneOverride`, M147;
`Target.attachToBrowserTarget`, M148 — exercised 9/9 here),
BiDi arms unchanged at 39, and the Puppeteer 25.19.0 pin (M149)
caused no BiDi breakage.

| Verdict | Path | Counted basis |
|---|---|---|
| **GREEN** | Puppeteer via BiDi | 22/22 path checks (run 3: 22/22); M122 gate 13/13 + M120 worker 6/6 fresh; 11/11 sites; 0 FAIL |
| **GREEN** | Playwright via CDP | 22/22 path checks (run 3: 22/22); M120 worker CDP 4/4 + M148 attach 9/9 fresh; 11/11 sites; 0 FAIL |

### §12.1 Comparison table (spec §6) — run 4

| Capability | Puppeteer BiDi | Playwright CDP |
|---|---|---|
| Connection | PASS | PASS |
| Session | PASS | PASS |
| Navigation | PASS | PASS |
| Title | PASS | PASS |
| DOM access | PASS | PASS |
| Locator | PASS | PASS |
| Evaluate | PASS (all origins resolve — Finding 1 stays CLOSED, §12.2) | PASS (all origins resolve — Finding 1 stays CLOSED, §12.2) |
| Screenshot | PASS | PASS |
| Lifecycle | PASS | PASS |
| 11-site smoke test | PASS (11/11) | PASS (11/11) |
| Page content | PASS (Finding 3 stays CLOSED, §12.4) | PASS (Finding 3 stays CLOSED, §12.4) |
| Disconnect | PASS | PASS |

### §12.2 Finding 1 — stays CLOSED: `page.evaluate` on pre-existing tabs resolves

`autocompat-evaluate-origins.mjs`
(`autocompat-evaluate-origins.log`), 10/10, exit 0, against one
`veyra both` process. Watchdog 20 s per evaluate (unchanged).

| Case | Origin | Run 3 | Run 4 |
|---|---|---|---|
| A | Tab Playwright navigated itself | ok in 93 ms, value 2 | ok in 42 ms, value 2 |
| B | Pre-existing blank tab (startup tab) | ok in 92 ms, value 2 | ok in 44 ms, value 2 |
| C1 | Tab navigated via BiDi, Playwright connected BEFORE the navigation | ok in 89 ms, value 2 | ok in 42 ms, value 2 |
| C2 | Tab navigated via BiDi, Playwright connected AFTER the navigation (2nd `connectOverCDP`) | ok in 94 ms, value 2 | ok in 45 ms, value 2 |
| D | Raw CDP `Runtime.evaluate` on the B tab and on the C tab | ok, value 2, both | ok, value 2, both |
| E | Raw BiDi `script.evaluate` on the Playwright-navigated tab | ok, title read | ok, title read |

Run-4 times (42–45 ms) are faster than run 3's (89–94 ms) on
the same host — same shape, no hang anywhere. The corrected
B/C2 expectations from run 3 (hang is now a failure) held: no
inversion was needed this run.

### §12.3 Finding 2 — stays CLOSED: stale keep-alive pool reuse fixed

`autocompat-stale-keepalive.mjs`
(`autocompat-stale-keepalive.log`), idle gap 25 s, both paths.
The script's checks assert the failure reproduces, so a fixed
engine makes the script exit 1 — that exit is the CLOSED
evidence, not a failure: **5/7 passed, the 2 "failures" are the
idle gotos SUCCEEDING** (`FAIL (bidi) goto after 25 s idle fails
with SendRequest: goto unexpectedly succeeded`; same for CDP —
both lines in `autocompat-stale-keepalive.err`). First goto,
different-host goto, and immediate retry all still pass on both
paths. M123's fix holds; no keep-alive failure was observed
anywhere else in this audit.

### §12.4 Finding 3 — stays CLOSED: `page.content()` works on both paths

- BiDi (`autocompat-bidi-path.log`): `{"ok":true,"passed":22,
  "failed":[]}` — `PASS (content) page.content contains the
  fixture marker`.
- CDP (`autocompat-cdp-path.log`): `{"ok":true,"passed":22,
  "failed":[]}` — same PASS line.
- Same-document cross-protocol reads still work in both
  directions (`autocompat-both-live.log`, 4/4, exit 0).

### §12.5 BiDi exception details still carry no message (unchanged, by design)

Re-confirmed in this run with a fresh raw-probe script
(`autocompat3-exception-asymmetry.mjs`,
`autocompat3-exception-asymmetry.log`, copied from the run-3
probe in the log dir only): `throw new
Error("hello-msg")` via raw BiDi `script.evaluate` returns
`exceptionDetails: {columnNumber: 6, exception: {type: "error"},
lineNumber: 0, text: "Uncaught", url: "about:blank"}` — no message,
no error name. The same throw via raw CDP `Runtime.evaluate`
returns the message:
`exception: {description: "Error: hello-msg (<devtools>:1:7)\n
at <main> (<devtools>:1:7)", subtype: "error", type: "object"}`.
**`columnNumber` is 6 on both paths** (M131, visible since run 3).
No check requires a BiDi message, so this does not block GREEN;
it remains a documented debuggability limitation.

### §12.6 11-site smoke test (both protocols) — 22/22

`smoke-cdp.log` + `smoke-bidi.log`, `smoke-table.md` (generated by
`tests/smoke/probe-to-table.py`, now with the fixed
"Puppeteer 25.19.0" label from phase 1): **22/22 PASS** — 11 sites
× 2 drivers, every step PASS, `firstFailure: null` everywhere.

| Site | CDP goto ms | BiDi goto ms |
|---|---|---|
| example.com | 643 | 563 |
| Wikipedia | 11,001 | 10,954 |
| Hacker News | 1,599 | 2,161 |
| TodoMVC | 2,275 | 2,609 |
| react.dev | 14,326 | 15,373 |
| vuejs.org | 4,884 | 3,481 |
| angular.dev | 2,549 | 2,018 |
| svelte.dev | 10,822 | 8,280 |
| nextjs.org | 13,646 | 10,588 |
| developer.mozilla.org | 4,132 | 5,329 |
| web.dev | 11,160 | 10,329 |

Wikipedia goto ~11.0 s on both drivers is live-network slowness,
not the engine — the page loads fully; `innerText` 109,583 (CDP)
/ 109,564 (BiDi), consistent with the ~109k `innerText` baseline
(run 3: 109,582 / 109,563; phase 1 this morning: 109,583 /
109,564). Heavy sites are faster than run 3 across the board
(react.dev ~14–15 s vs ~32 s) — live variance / host contention,
the same mirror phase 1 saw in its benchmarks; all steps still
PASS. Note: `smoke-bidi.log` carries one trailing non-site line
(`{"kind":"api-checklist",...}` — CSS.supports, canvas 2d,
iframe, svg spot-checks emitted by the probe); it is not a 12th
site and is not counted in the 22 rows.

### §12.7 Method recounts (from dispatch code, not claims)

**CDP: 84 methods across 15 domains (run 3: 82).** Counted the
same way as run 3: distinct `Domain.Method` strings in the
dispatch region (`crates/veyra-devtools/src/server.rs:2194-6090`,
`handle_message` through the event-emission code — the region
moved as the file grew to 6,090 lines), minus event names. The
region holds **98** distinct strings; the run-2 convention
subtracts 14 event names (5 Page + 5 Target + 2 Runtime + 2
Fetch — same set as run 3, no new events) = **84**. Per-domain
(methods): Page 16, Target 12, DOM 10, Runtime 7, Network 6,
Emulation 6, Fetch 6, Input 4, Browser 4, Storage 3, Audits 2,
Inspector 2, Log 2, Performance 2, WebMCP 2. Delta vs run 3:
Target 11 → 12 (`Target.attachToBrowserTarget`, M148),
Emulation 5 → 6 (`Emulation.setTimezoneOverride`, M147) — the
only changes.
**Convention note (same as run 3):** strictly, the CDP spec
classifies `DOM.setChildNodes` as an event, not a method — it is
emitted, never handled as an incoming call. By strict
classification the total is **83** (DOM 9), and run 3's strict
total was 81 — the delta is +2 methods either way
(`Emulation.setTimezoneOverride` + `Target.attachToBrowserTarget`).
The headline 84 follows run 2's convention for comparability;
the strict count is recorded here, not hidden.

**BiDi: 39 command arms (run 3: 39 — unchanged).** Counted from
the `dispatch()` match (`crates/veyra-bidi/src/dispatch.rs:70-240`):
session 5, browser 4, browsingContext 9, network 9, script 7
(incl. the `createRealm` extension), input 2, storage 3.
(`log.entryAdded` appears only in doc comments / subscription
code, not as an arm — same as run 3.)

### §12.8 Regression evidence

- By citation (capability-aware re-run 4, same day,
  `TEST_RESULTS.md` §12): battery 1728/1748/1728/66, regressions
  179/179, raw 16/16, Gate 3 23/23, fuzz 2000/2000, jscompat
  78/0/0 both drivers.
- Fresh in this audit: M122 combined gate 13/13
  (`gate-m122-combined.log`), M120 worker BiDi 6/6
  (`gate-m120-worker-bidi.log`: worker listed, evaluate mark 42,
  destroyed, `pageerror` with stack, `postMessage` echo),
  M120 worker CDP 4/4 (`gate-m120-worker-cdp.log`), M148 attach
  gate 9/9 (`gate-m148-attach.log`: `newBrowserCDPSession`,
  `getVersion`/`getTargets` via browser session,
  `newCDPSession` evaluate, `exceptionThrown` on page session,
  `targetCreated` on browser session, detach without destroyed
  event, dead-session `-32602` errors, detach emitting
  destroyed). The worker listing works (M141's
  starvation-by-silence fix) — the BiDi gate lists the worker
  (`workersListed.count: 1`) without a nudge.
- M146 open watch items (parent-side, NOT touched by this audit):
  auth race in `veyra both` mode, M123 retry guard,
  interception-override end-to-end gate. The M148 item
  (`Target.attachToBrowserTarget`) is CLOSED by this audit's
  9/9 exercise. This audit exercised `veyra both` (origins,
  both-live, asymmetry probe) without auth interception, so the
  combined-mode auth race was not probed.
- M151 open follow-ups (`Response.redirected`,
  `Response.clone()`, XHR `setRequestHeader` forbidden names;
  M144 §5.3 citation untraceable): no gates exist — not tested
  here, not claimed.
- No engine code changed (no `.rs` under `crates/` modified
  during the audit; build debug 3.00 s / release 0.86 s, exit 0,
  incremental), no mocks, no regression-script edits. One probe
  script added in the log dir only
  (`autocompat3-exception-asymmetry.mjs`, copied from the run-3
  probe). No probe run failed during the work. `pgrep -x veyra`
  is empty at the end of every script run.
- No new findings. No FAIL, no PARTIAL, no BLOCKED in this run.
  DEFERRED: 0.

### §12.9 — Parent verification (2026-11-30 ~08:56 WIB, independent re-checks)

- **Files/logs:** doc 42,719 B; log dir 28 files; §§1–11 untouched.
  No `.rs` under `crates/` modified during the run (parent check:
  nothing newer than 2026-11-30 08:45); no leftover `veyra`/`cargo`
  processes. The one recorded non-zero exec in the builder's run is
  the F2 keep-alive script's expected exit 1 (see below) — no
  unaddressed failure.
- **Headlines read from the logs:** BiDi and CDP both
  `{"ok":true,"passed":22,"failed":[]}`; smoke 22/22
  (`firstFailure: null` 11+11); combined gate M122
  `{"ok":true,"passed":13,"failed":[]}`; both-live
  `{"ok":true,"passed":4,"failed":[]}`; worker BiDi log shows
  listed 1 / evaluate mark 42 / destroyed 1 / pageError with stack
  / postMessage echo; worker CDP `{"ok":true,"failures":[]}`.
- **F1 CLOSED — confirmed:** evaluate-origins log
  `{"ok":true,...,"passed":10,"failed":[]}` — A 42 ms, B 44 ms,
  C1 42 ms, C2 45 ms, D/E ok. The former hangs (B, C2) now resolve
  in ~45 ms, faster than run 3's 89–94 ms.
- **F2 CLOSED — confirmed:** stale-keepalive log
  `{"ok":false,"passed":5,"failed":[...]}` with the two "failures"
  reading `goto unexpectedly succeeded` (2 occurrences in the
  .err, both drivers). The exit-1 IS the closed evidence, exactly
  as the plan prescribed — the idle goto no longer fails.
- **F3 CLOSED — confirmed:** `PASS (content) page.content contains
  the fixture marker` in BOTH path logs, inside 22/22 summaries.
- **CDP recount (parent, from the code):** region
  `server.rs:2194-6090` holds **98** distinct `Domain.Method`
  strings; per-domain strings Page 21, Target 17, DOM 10,
  Runtime 9, Fetch 8, Network 6, Emulation 6, Browser 4, Input 4,
  Storage 3, Audits 2, Inspector 2, Log 2, Performance 2,
  WebMCP 2. Minus the same 14 events as run 3 (5 Page + 5 Target
  + 2 Runtime + 2 Fetch) = **84 methods headline**; per-domain
  methods Page 16, Target 12, DOM 10, Runtime 7, Network 6,
  Emulation 6, Fetch 6, Input 4, Browser 4, Storage 3, Audits 2,
  Inspector 2, Log 2, Performance 2, WebMCP 2. Strict 83
  (`DOM.setChildNodes` is an event). Delta vs run 3 is exactly
  two methods: Target 11→12 (`Target.attachToBrowserTarget`,
  M148) and Emulation 5→6 (`Emulation.setTimezoneOverride`,
  M147) — `Fetch.continueWithAuth` (M146) already counted in
  run 3's 82. `Target.attachToBrowserTarget` verified present in
  the dispatch (`server.rs:2653`).
- **BiDi recount (parent):** 39 arms unchanged — session 5,
  browser 4, browsingContext 9, network 9, script 7, input 2,
  storage 3. Note: `dispatch.rs` contains a 17th
  `browsingContext.*` string, `browsingContext.foo`, but it is a
  unit-test fixture (M53 `unknown_method_is_an_error_not_a_success`,
  line 5539) asserting an unknown method errors — not an arm.
- **M148 attach exercise — confirmed:** `gate-m148-attach.log`
  `{"ok":true,"passed":9,"failed":[],"total":9}`. The M146 watch
  item (`Target.attachToBrowserTarget`) is CLOSED by this exercise.
- **Exception asymmetry re-confirmed** (fresh raw probe, exit 0):
  BiDi `{columnNumber: 6, exception: {type: "error"}, text:
  "Uncaught"}` — no message; CDP `{columnNumber: 6, description:
  "Error: hello-msg (<devtools>:1:7)...", text: "Uncaught"}`.
  Documented limitation, not a finding. M131 fixed line/column
  only, as recorded.
- **Smoke:** 22/22; Wikipedia CDP goto 11,001 ms / innerText
  109,583, BiDi 10,954 ms / 109,564 — baseline unchanged. The
  trailing `{"kind":"api-checklist",...}` line in `smoke-bidi.log`
  is a checklist record, not a 12th site; the table correctly
  counts 22 rows. Heavy sites faster than run 3 (react.dev
  ~15 s vs ~32 s) — live variance / host contention, same mirror
  as phase 1; all steps PASS. Smoke table uses the phase-1-fixed
  label (Puppeteer 25.19.0, 11 occurrences).
- **Verdict: phase 2 VERIFIED. Both paths GREEN again — BiDi
  22/22, CDP 22/22.** All three run-2 findings stay CLOSED with
  their own repros; no new findings; DEFERRED 0. CDP 84 methods
  / 15 domains (strict 83), BiDi 39 arms.

## §13. Run 5 — re-run against the M152–M153 baseline (2026-11-30)

Re-run ordered by El (2026-11-30 17:28 WIB) after M153 DONE &
verified. Plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN3.md`.
All logs: `~/workspace/autocompat4-logs-v/` (43 files: one .log +
.err per script, plus builds, the smoke table, and four new
probe scripts in the log dir only — exception-asymmetry,
ax-crosscheck, unknown-method, and one diagnostic dump). Baseline: capability-aware
re-run 5 (testing #1, same day): matrix 181 features / 50
VERIFIED, battery 1761/1781/1761/66, regressions 180/180, raw
16/16, Gate 3 23/23, smoke 22/22, jscompat 80/0/0 both drivers,
CDP 91 methods.

### §13.0 Summary

All three run-2 findings stay **CLOSED** — each re-verified with
its own repro, not assumed from the milestones having shipped.
Both paths pass every check again. The only remaining asymmetry
is the documented BiDi exception-message design (§13.5), which
no check requires. The M152–M153 delta landed cleanly on the
automation surface: CDP grew 83 → 91 methods (the 8 new
`Accessibility` methods, M153 — exercised 44/44 here, plus a
fresh ariaSnapshot-vs-tree cross-check that agrees 6/6), BiDi
arms unchanged at 39, and the M152 CORS follow-ups
(`Response.redirected`, `Response.clone()`, XHR `setRequestHeader`
forbidden rejection) re-proved 32/32 BiDi + 31/31 CDP in the
regression set.

| Verdict | Path | Counted basis |
|---|---|---|
| **GREEN** | Puppeteer via BiDi | 22/22 path checks (run 4: 22/22); M122 gate 13/13 + M120 worker 6/6 fresh; 11/11 sites; 0 FAIL |
| **GREEN** | Playwright via CDP | 22/22 path checks (run 4: 22/22); M120 worker CDP 4/4 + M148 attach 9/9 + M153 ax gate 44/44 fresh; 11/11 sites; 0 FAIL |

### §13.1 Comparison table (spec §6) — run 5

| Capability | Puppeteer BiDi | Playwright CDP |
|---|---|---|
| Connection | PASS | PASS |
| Session | PASS | PASS |
| Navigation | PASS | PASS |
| Title | PASS | PASS |
| DOM access | PASS | PASS |
| Locator | PASS | PASS |
| Evaluate | PASS (all origins resolve — Finding 1 stays CLOSED, §13.2) | PASS (all origins resolve — Finding 1 stays CLOSED, §13.2) |
| Screenshot | PASS | PASS |
| Lifecycle | PASS | PASS |
| 11-site smoke test | PASS (11/11) | PASS (11/11) |
| Page content | PASS (Finding 3 stays CLOSED, §13.4) | PASS (Finding 3 stays CLOSED, §13.4) |
| Disconnect | PASS | PASS |
| Accessibility tree | — (no BiDi surface; M153 is CDP-only) | PASS (44/44 gate + 6/6 ariaSnapshot cross-check, §13.7) |

### §13.2 Finding 1 — stays CLOSED: `page.evaluate` on pre-existing tabs resolves

`autocompat-evaluate-origins.mjs`
(`autocompat-evaluate-origins.log`), 10/10, exit 0, against one
`veyra both` process. Watchdog 20 s per evaluate (unchanged).

| Case | Origin | Run 4 | Run 5 |
|---|---|---|---|
| A | Tab Playwright navigated itself | ok in 42 ms, value 2 | ok in 47 ms, value 2 |
| B | Pre-existing blank tab (startup tab) | ok in 44 ms, value 2 | ok in 42 ms, value 2 |
| C1 | Tab navigated via BiDi, Playwright connected BEFORE the navigation | ok in 42 ms, value 2 | ok in 42 ms, value 2 |
| C2 | Tab navigated via BiDi, Playwright connected AFTER the navigation (2nd `connectOverCDP`) | ok in 45 ms, value 2 | ok in 51 ms, value 2 |
| D | Raw CDP `Runtime.evaluate` on the B tab and on the C tab | ok, value 2, both | ok, value 2, both |
| E | Raw BiDi `script.evaluate` on the Playwright-navigated tab | ok, title read | ok, title read |

Run-5 times (42–51 ms) are in the same band as run 4's
(42–45 ms) on the same host — same shape, no hang anywhere.
The corrected B/C2 expectations from run 3 (hang is now a
failure) held: no inversion was needed this run.

### §13.3 Finding 2 — stays CLOSED: stale keep-alive pool reuse fixed

`autocompat-stale-keepalive.mjs`
(`autocompat-stale-keepalive.log`), idle gap 25 s, both paths.
The script's checks assert the failure reproduces, so a fixed
engine makes the script exit 1 — that exit is the CLOSED
evidence, not a failure: **5/7 passed, the 2 "failures" are the
idle gotos SUCCEEDING** (`FAIL (bidi) goto after 25 s idle fails
with SendRequest: goto unexpectedly succeeded`; same for CDP —
both lines in `autocompat-stale-keepalive.err`). First goto,
different-host goto, and immediate retry all still pass on both
paths. M123's fix holds; no keep-alive failure was observed
anywhere else in this audit.

### §13.4 Finding 3 — stays CLOSED: `page.content()` works on both paths

- BiDi (`autocompat-bidi-path.log`): `{"ok":true,"passed":22,
  "failed":[]}` — `PASS (content) page.content contains the
  fixture marker` in `autocompat-bidi-path.err` (the 22 PASS
  lines go to stderr, not the .log — the run-4 doc cited the
  log; corrected here).
- CDP (`autocompat-cdp-path.log`): `{"ok":true,"passed":22,
  "failed":[]}` — same PASS line in `autocompat-cdp-path.err`.
- Same-document cross-protocol reads still work in both
  directions (`autocompat-both-live.log`, 4/4, exit 0).

### §13.5 BiDi exception details still carry no message (unchanged, by design)

Re-confirmed in this run with a fresh raw-probe script
(`autocompat4-exception-asymmetry.mjs`,
`autocompat4-exception-asymmetry.log`, copied from the run-4
probe in the log dir only): `throw new
Error("hello-msg")` via raw BiDi `script.evaluate` returns
`exceptionDetails: {columnNumber: 6, exception: {type: "error"},
lineNumber: 0, text: "Uncaught", url: "about:blank"}` — no message,
no error name. The same throw via raw CDP `Runtime.evaluate`
returns the message:
`exceptionDetails: {columnNumber: 6, exception: {description:
"Error: hello-msg (<devtools>:1:7)\n    at <main>
(<devtools>:1:7)", subtype: "error", type: "object"},
exceptionId: 2, lineNumber: 0, text: "Uncaught", url:
"about:blank"}`.
**`columnNumber` is 6 on both paths** (M131, visible since run 3).
No check requires a BiDi message, so this does not block GREEN;
it remains a documented debuggability limitation.

### §13.6 11-site smoke test (both protocols) — 22/22

`smoke-cdp.log` + `smoke-bidi.log`, `smoke-table.md` (generated by
`tests/smoke/probe-to-table.py`, with the fixed "Puppeteer
25.19.0" label from phase 1): **22/22 PASS** — 11 sites
× 2 drivers, every step PASS, `firstFailure: null` everywhere.

| Site | CDP goto ms | BiDi goto ms |
|---|---|---|
| example.com | 712 | 731 |
| Wikipedia | 13,373 | 8,575 |
| Hacker News | 1,434 | 856 |
| TodoMVC | 2,657 | 2,455 |
| react.dev | 15,539 | 19,015 |
| vuejs.org | 5,334 | 5,441 |
| angular.dev | 1,816 | 2,620 |
| svelte.dev | 8,503 | 9,569 |
| nextjs.org | 13,478 | 14,338 |
| developer.mozilla.org | 5,048 | 5,770 |
| web.dev | 10,202 | 11,989 |

Wikipedia goto is live-network slowness on both drivers (CDP
13.4 s, BiDi 8.6 s), not the engine — the page loads fully;
`innerText` 109,583 (CDP) / 109,564 (BiDi), consistent with the
~109k `innerText` baseline (run 4: 109,583 / 109,564). Heavy
sites sit in the usual live-variance band vs run 4 (react.dev
15.5–19.0 s vs 14.3–15.4 s, nextjs.org 13.5–14.3 s vs 10.6–13.6
s); all steps still PASS. Note: `smoke-bidi.log` carries one
trailing non-site line (`{"kind":"api-checklist",...}` — CSS.supports,
canvas 2d, iframe, svg spot-checks emitted by the probe); it is
not a 12th site and is not counted in the 22 rows.
**Run incident (not an engine failure):** the first BiDi smoke
attempt was killed mid-run by a service restart — the log stopped
at 6/11 sites with the todomvc line cut off, no `veyra`/`node`
straggler left behind. The probe was re-run whole and completed
11/11, exit 0; only the re-run log is cited above.

### §13.7 Method recounts (from dispatch code, not claims) + the M153 surface

**CDP: 91 methods across 16 domains (run 4: 83).** Counted from
the dispatch region (`crates/veyra-devtools/src/server.rs:2241-6292`,
`handle_message` to end of file — the region moved as the file
grew to 6,292 lines): the region holds **106** distinct
`Domain.Method` strings; **15** of them are events, so **91**
are methods. Per-domain (strings → methods): Accessibility
8 → 8, Page 21 → 16, Target 17 → 12, DOM 10 → 9, Runtime
9 → 7, Fetch 8 → 6, Network 6 → 6, Emulation 6 → 6, Browser
4 → 4, Input 4 → 4, Storage 3 → 3, Audits 2 → 2, Inspector
2 → 2, Log 2 → 2, Performance 2 → 2, WebMCP 2 → 2. Delta vs
run 4 is exactly the 8 Accessibility methods — every other
domain is byte-identical in count.
**Parent corrections of the run-2 convention (this run, twice):**
the old convention subtracted 14 event names (5 Page + 5 Target +
2 Runtime + 2 Fetch) and counted `DOM.setChildNodes` as a
method, giving 92 here (84 in run 4, 82 in run 3). Three of
those 14 names do not exist in the code at all —
`Page.frameStartedLoading` and `Page.frameStoppedLoading` have
zero occurrences anywhere in `crates/`, and
`Target.targetCrashed` appears only in a comment at
`server.rs:4904` ("no `targetCrashed`") — while
`DOM.setChildNodes` IS an event (emitted via `CdpEvent::new`,
`server.rs:3294-3298`), not a method. That correction alone
gave 94. The Veyra parent then found three more real events
the first correction had missed — `Page.lifecycleEvent`
(emitted `server.rs:5629, 5649, 5722, 5764, 5855, 5884`),
`Page.navigatedWithinDocument` (`server.rs:5798, 5814`), and
`Target.detachedFromTarget` (`server.rs:5482, 5493`, both
`CdpEvent::new` and `for_session`) — so the real event strings
in the region are 15 and the true count is **91**. The run-3 /
run-4 absolutes are 82 / 83 (the reported 82 was right in run
3 by coincidence, 84 was 1 high in run 4); the milestone
deltas are unaffected (+8 run 4→5).

**BiDi: 39 command arms (run 4: 39 — unchanged).** Counted from
the `dispatch()` match (`crates/veyra-bidi/src/dispatch.rs:70-240`):
session 5, browser 4, browsingContext 9, network 9, script 7
(incl. the `createRealm` extension), input 2, storage 3.
(`browsingContext.foo` is still at `dispatch.rs:5539` — the M53
unit-test fixture, not an arm — same as run 4.)

**M153 Accessibility surface, exercised fresh in this audit:**
- Ax gate re-run from this run's log dir
  (`playwright-ax-tree.mjs`, `gate-ax-tree.log`):
  **44/44** (37 named checks), exit 0. Not cited from the M153
  gate log.
- ariaSnapshot-vs-tree cross-check (new probe in the log dir
  only, `autocompat4-ax-crosscheck.mjs`): `page.ariaSnapshot()`
  and `Accessibility.getFullAXTree` on the SAME fixture page
  agree on all 6 expected (role, name) pairs — heading
  "Crosscheck", button "Buy now", link "Docs", textbox "Search",
  checkbox "Agree", img "Badge" (exit 0,
  `autocompat4-ax-crosscheck.log`). **Probe bug, owned:** the
  probe's first version expected the CDP-spec role string
  `"image"` and failed the img pair; the tree does contain the
  node — Veyra's gated role string is `"img"` (ax gate checks
  11/12 assert `N('img', ...)`; `ax.rs` maps the image token to
  `"img"`). The expectation was corrected and the probe re-run
  to 6/6. Not an engine finding.
- Unknown-method behaviour (new probe in the log dir only,
  `autocompat4-unknown-method.mjs`): raw-WS call to
  `Accessibility.noSuchMethod` returns `{"code": -32601,
  "message": "Method not found"}` (exit 0,
  `autocompat4-unknown-method.log`) — an unknown method errors,
  never succeeds.
- M152 CORS follow-ups re-proved in the regression set:
  cors-fetch **32/32 BiDi + 31/31 CDP** (exit 0 both), XHR 92
  assertions both, ALL OK (phase 1 §13.6 has the same tallies
  from its own run).

### §13.8 Regression evidence

- By citation (capability-aware re-run 5, same day,
  `TEST_RESULTS.md` §13): battery 1761/1781/1761/66, regressions
  180/180, raw 16/16, Gate 3 23/23, fuzz 2000/2000, jscompat
  80/0/0 both drivers. **TND note (from phase 1): the M153
  eval's TND figure 103/52 is wrong — the failed-sum is 103/47
  (verified from the m152, m153 and run-5 logs). 103/52 is not
  quoted anywhere in this phase's docs.**
- Fresh in this audit: M122 combined gate 13/13
  (`gate-m122-combined.log`), M120 worker BiDi 6/6
  (`gate-m120-worker-bidi.log`: worker listed, evaluate mark 42,
  destroyed, `pageerror` with stack, `postMessage` echo),
  M120 worker CDP 4/4 (`gate-m120-worker-cdp.log`), M148 attach
  gate 9/9 (`gate-m148-attach.log`), M153 ax gate 44/44
  (`gate-ax-tree.log`). The worker listing works (M141's
  starvation-by-silence fix) — the BiDi gate lists the worker
  (`workersListed.count: 1`) without a nudge.
- M146 open watch items (parent-side, NOT touched by this audit):
  auth race in `veyra both` mode, M123 retry guard,
  interception-override end-to-end gate. The M148 item
  (`Target.attachToBrowserTarget`) is CLOSED by this audit's
  9/9 exercise. This audit exercised `veyra both` (origins,
  both-live, asymmetry probe) without auth interception, so the
  combined-mode auth race was not probed.
- M153 open follow-ups (parent-side, NOT tested here — recorded
  as context, not as audit findings): AX events, BiDi
  `accessibility` locator, table IDL (`<th>` crashes Playwright's
  ariaSnapshot distiller — the cross-check fixture deliberately
  has no `<th>`), label IDL (`input.labels` / `label.control` /
  `label.htmlFor` absent — the cross-check fixture uses
  `aria-label`, not `<label>`; the CDP tree resolves labels by
  DOM traversal and is unaffected).
- No engine code changed (no `.rs` under `crates/` modified
  during the audit; build debug 2.52 s / release 0.91 s, exit 0,
  incremental; shas reproduce the M153 parent's — debug
  `4262c2dd…`, release `4945a928…`), no mocks, no regression-script
  edits. Three probe scripts added in the log dir only
  (`autocompat4-exception-asymmetry.mjs`,
  `autocompat4-ax-crosscheck.mjs`,
  `autocompat4-unknown-method.mjs`) plus one diagnostic dump
  (`autocompat4-ax-dump.mjs`, used to resolve the probe's img
  expectation). No probe run failed during the work except the
  service-restart kill of the first BiDi smoke attempt (§13.6)
  and the first cross-check run, which failed on the probe's own
  wrong `"image"` expectation (§13.7) — both re-run and green.
  `pgrep -x veyra` is empty at the end of every script run.
- No new findings. No FAIL, no PARTIAL, no BLOCKED in this run.
  DEFERRED: 0.

### §13.9 — Parent verification (2026-11-30 ~18:30 WIB, independent re-checks)

Independent re-checks by the parent agent; the verdicts stand, with
one count corrected (see below).

- **Files/logs:** doc 60,768 B (after the parent's count fixes
  below); BiDi results 10,126 B; CDP results 11,953 B; log dir
  `~/workspace/autocompat4-logs-v/` 43 files. The run-2/run-3/run-4
  parent-verification sections above are intact (§12.9 still at
  line 845). No `.rs` under `crates/` / `tests/` modified after
  the run started (11:07 UTC); no leftover `veyra` / `cargo` /
  `rustc` / `node` processes. The two recorded non-zero execs in
  the builder's run are the documented incidents: a SIGTERM
  (service restart killing the first BiDi smoke attempt mid-run)
  and its companion failure — both accounted for, deliverables
  and logs complete.
- **Headline counts read from the logs:** BiDi and CDP both
  `{"ok":true,"passed":22,"failed":[]}`; smoke 11 rows per
  driver, `firstFailure: null` on all 11 each — 22/22; combined
  gate `{"ok":true,"passed":13,"failed":[]}` (13/13); worker
  BiDi `ok:true` (listed 1, evaluate mark 42, destroyed 1,
  pageError `Error: boom-worker` with stack, postMessage
  `echo:ping`) — 6/6; worker CDP `{"ok":true,"failures":[]}` —
  4/4; both-live `{"ok":true,"passed":4,"failed":[]}` — 4/4;
  M148 attach `{"ok":true,"passed":9,"failed":[],"total":9}` —
  9/9. DEFERRED 0.
- **F1–F3 CLOSED — confirmed from the logs:** evaluate matrix
  `{"passed":10,"failed":[]}` — A 47 ms, B 42 ms, C1 42 ms,
  C2 51 ms, D/E ok (faster than run 4's 42–45 ms on the same
  host); keep-alive `{"ok":false,"passed":5,"failed":["(bidi)
  goto after 25 s idle fails with SendRequest","(cdp) goto
  after 25 s idle fails with SendRequest"]}` — exit 1 with 5/7,
  and `goto unexpectedly succeeded` appears exactly twice, in
  the `.err` file (0 in the `.log`) — exit-1 IS the proof;
  `page.content()` — the builder's correction is RIGHT: the
  `PASS (content)` lines live in the `.err` files (1 each) and
  NOT in the `.log` files (0 each) on both paths. The run-4
  doc's citation of the log was wrong; the fix in both results
  docs and §13.4 is verified by the parent.
- **CDP recount — CORRECTED by the parent, twice (92 → 94 →
  91):** the builder counted 106 distinct strings in
  `server.rs:2241-6292` and subtracted the run-2 convention's
  14 events = 92, exactly as the plan asked. The parent
  re-counted from the code and the convention is wrong: three
  of the 14 event names do not exist in the code at all —
  `Page.frameStartedLoading` and `Page.frameStoppedLoading`
  have zero occurrences anywhere in `crates/`, and
  `Target.targetCrashed` appears only in a comment at
  `server.rs:4904` ("no `targetCrashed`") — while
  `DOM.setChildNodes` IS an event (emitted via
  `CdpEvent::new`, `server.rs:3294-3298`), not a method. That
  gave 94 — and the Veyra parent then found three more real
  events the first correction had missed:
  `Page.lifecycleEvent` (`server.rs:5629, 5649, 5722, 5764,
  5855, 5884`), `Page.navigatedWithinDocument`
  (`server.rs:5798, 5814`), and `Target.detachedFromTarget`
  (`server.rs:5482, 5493`). The testing parent re-checked all
  three emission sites from the code: `lifecycleEvent` and
  `navigatedWithinDocument` are emitted via
  `CdpEvent::for_session`/`new`, and `detachedFromTarget`
  via both `CdpEvent::new` and `for_session`. The real event
  strings in the region are 15, so the true count is **91
  methods / 16 domains** — per-domain methods: Accessibility
  8, Page 16 (21−5), Target 12 (17−5), DOM 9 (10−1), Runtime
  7, Network 6, Emulation 6, Fetch 6, Input 4, Browser 4,
  Storage 3, Audits 2, Inspector 2, Log 2, Performance 2,
  WebMCP 2 (= 91). The run-3/run-4 absolutes are 82 / 83
  (the reported 82 was right in run 3 by coincidence, 84 was
  1 high in run 4); the milestone delta run 4→5 is exactly
  +8 (the Accessibility domain). The parent fixed the count
  in place in §13.7, both results docs, the matrix (§8 note),
  and the jscompat doc's closing line — the builder's
  arithmetic was right both times; the event list it was told
  to follow was incomplete, twice.
  One label note for the Veyra parent's record: its correction
  message names `Target.targetInfoChanged` as the third missed
  event, but that name was already in the first correction's
  list (it was subtracted as one of the 4 Target events, 17 →
  13, emitted at `server.rs:5574` in the
  `TargetEvent::InfoChanged` arm). The third missed name is
  `Target.detachedFromTarget`. The totals agree either way
  (91); only the label differs.
- **BiDi arms — confirmed 39:** the parent counted the
  dispatch arms itself: session 5, browser 4, browsingContext
  9 methods (17 strings = 9 methods + 7 events + the M53
  `foo` fixture at `dispatch.rs:5539`), network 9 methods
  (15 strings = 9 methods + 5 events + `setCacheDisabled`,
  which is a comment/test-list entry at `dispatch.rs:175` /
  `:7448`, not an arm), script 7, input 2, storage 3.
  Unchanged from run 4.
- **Ax gate + cross-check — confirmed from this run's logs:**
  `gate-ax-tree.log`
  `{"ok":true,"passed":44,"failed":[],"total":44}` — 44/44
  from this run, not the M153 gate log. The ariaSnapshot
  cross-check log shows all 6 pairs `cdp:true, snapshot:true,
  ok:true` (heading/button/link/textbox/checkbox/img) with
  `"agree":true`; the snapshot lines show `- img "Badge"` —
  the tree's role string is `img`, and the parent confirmed
  `"role":"img"` in the independent `autocompat4-ax-dump.log`
  too, so the probe's first-run expectation (`"image"`) was
  the bug, not the tree. The `ax.rs` image→img mapping the
  builder cites (ax gate checks 11/12) is consistent with
  both logs.
- **Unknown method:** `Accessibility.noSuchMethod` →
  `{"code":-32601,"message":"Method not found"}`,
  `gotExpectedError:true` — an unknown method errors, never
  succeeds.
- **Exception asymmetry — re-confirmed verbatim from the fresh
  probe:** BiDi `{"columnNumber":6,"exception":{"type":"error"},
  "lineNumber":0,"text":"Uncaught","url":"about:blank"}` (no
  message); CDP `{"columnNumber":6,"description":"Error:
  hello-msg (<devtools>:1:7)...","text":"Uncaught"}`.
  Documented limitation, not a finding.
- **M152 re-proved:** cors-fetch BiDi `{"passed":32,
  "total":32}` and CDP `{"passed":31,"total":31}` from this
  run's own logs (all named checks listed). XHR is cited from
  phase 1's run the same day (92 assertions both, ALL OK) —
  the citation is explicit in §13.8, not passed off as this
  run's log.
- **Smoke / Wikipedia:** CDP goto 13,373 ms / innerText
  109,583, BiDi 8,575 ms / 109,564 — baseline NOT changed.
  The first BiDi smoke attempt was killed by a service restart
  at 6/11 sites; the final `smoke-bidi.log` is whole (11 rows,
  all `firstFailure: null`) — the re-run is complete, no
  straggler.
- **Build shas:** the parent sha256-summed the current
  binaries itself: debug `4262c2ddc3e98943…`, release
  `4945a928b9b750b8…` — the M153 parent's shas again (third
  consecutive reproduction; the M153 builder's shas stay
  unreproduced).
- **Verdict: testing #2 re-run VERIFIED. Overall GREEN stands —
  BiDi 22/22, CDP 22/22, CDP 91 methods / 16 domains, BiDi 39
  arms.** F1–F3 stay closed with their own repros; the ax gate
  and the ariaSnapshot cross-check confirm the M153 surface
  from the automation side; no new findings. The one
  substantive correction of this phase is the parent's own —
  twice: the CDP method count was first corrected 92 → 94
  (phantom events in the run-2 convention), then 94 → 91
  (three real events the first correction missed), now fixed
  to 91.

## §14. Run 6 — re-run against the M154–M160 baseline (2026-12-02)

Re-run ordered by the Veyra parent (2026-12-02 ~22:09 WIB) after M160
DONE & verified. Plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN4.md`.
All logs: `~/workspace/autocompat5-logs-v/` (39 files: one .log +
.err per script, plus builds, the smoke table, and three new
probe scripts in the log dir only — exception-asymmetry,
ax-crosscheck, unknown-method). Baseline: capability-aware
re-run 6 (testing #1, same day): matrix 187 features / 57
VERIFIED, battery 1821/1841/1821-effective/66, regressions
193/193 effective, raw 16/16, Gate 3 23/23, smoke 22/22,
jscompat 80/0/0 both drivers, CDP 91 methods.

### §14.0 Summary

All three run-2 findings stay **CLOSED** — each re-verified with
its own repro, not assumed from the milestones having shipped.
Both paths pass every check again. The only remaining asymmetry
is the documented BiDi exception-message design (§14.5), which
no check requires. The M154–M160 delta landed cleanly on the
automation surface: CDP is unchanged at 91 methods / 16 domains
(delta zero in every domain vs run 5 — §14.7), BiDi arms
unchanged at 39, the M155 `userContext` gate runs 12/12 over
raw WebSocket, the ax gate runs 44/44 again, and the
ariaSnapshot-vs-tree cross-check now agrees 9/9 — including a
`<th>` columnheader pair and a natively labelled textbox, the
two M153 §5.2 gaps M154 closed. The M152 CORS follow-ups
(`Response.redirected`, `Response.clone()`, XHR `setRequestHeader`
forbidden rejection) re-proved 32/32 BiDi + 31/31 CDP in the
regression set (phase 1 §14.6).

| Verdict | Path | Counted basis |
|---|---|---|
| **GREEN** | Puppeteer via BiDi | 22/22 path checks (run 5: 22/22); M122 gate 13/13 + M120 worker 6/6 + userContext gate 12/12 fresh; 11/11 sites; 0 FAIL |
| **GREEN** | Playwright via CDP | 22/22 path checks (run 5: 22/22); M120 worker CDP 4/4 + M148 attach 9/9 + M153 ax gate 44/44 + 9/9 ariaSnapshot cross-check fresh; 11/11 sites; 0 FAIL |

### §14.1 Comparison table (spec §6) — run 6

| Capability | Puppeteer BiDi | Playwright CDP |
|---|---|---|
| Connection | PASS | PASS |
| Session | PASS | PASS |
| Navigation | PASS | PASS |
| Title | PASS | PASS |
| DOM access | PASS | PASS |
| Locator | PASS | PASS |
| Evaluate | PASS (all origins resolve — Finding 1 stays CLOSED, §14.2) | PASS (all origins resolve — Finding 1 stays CLOSED, §14.2) |
| Screenshot | PASS | PASS |
| Lifecycle | PASS | PASS |
| 11-site smoke test | PASS (11/11) | PASS (11/11) |
| Page content | PASS (Finding 3 stays CLOSED, §14.4) | PASS (Finding 3 stays CLOSED, §14.4) |
| Disconnect | PASS | PASS |
| Accessibility tree | — (no BiDi surface; M153 is CDP-only) | PASS (44/44 gate + 9/9 ariaSnapshot cross-check with `<th>` + labelled textbox, §14.7) |
| userContext on payloads | PASS (12/12 raw-WS gate, M155, §14.7) | — (BiDi-only surface) |

### §14.2 Finding 1 — stays CLOSED: `page.evaluate` on pre-existing tabs resolves

`autocompat-evaluate-origins.mjs`
(`autocompat-evaluate-origins.log`), 10/10, exit 0, against one
`veyra both` process. Watchdog 20 s per evaluate (unchanged).

| Case | Origin | Run 5 | Run 6 |
|---|---|---|---|
| A | Tab Playwright navigated itself | ok in 47 ms, value 2 | ok in 62 ms, value 2 |
| B | Pre-existing blank tab (startup tab) | ok in 42 ms, value 2 | ok in 69 ms, value 2 |
| C1 | Tab navigated via BiDi, Playwright connected BEFORE the navigation | ok in 42 ms, value 2 | ok in 60 ms, value 2 |
| C2 | Tab navigated via BiDi, Playwright connected AFTER the navigation (2nd `connectOverCDP`) | ok in 51 ms, value 2 | ok in 55 ms, value 2 |
| D | Raw CDP `Runtime.evaluate` on the B tab and on the C tab | ok, value 2, both | ok, value 2, both |
| E | Raw BiDi `script.evaluate` on the Playwright-navigated tab | ok, title read | ok, title read |

Run-6 times (55–69 ms) are in the same band as run 5's
(42–51 ms) on the same host — same shape, no hang anywhere.
The corrected B/C2 expectations from run 3 (hang is now a
failure) held: no inversion was needed this run.

### §14.3 Finding 2 — stays CLOSED: stale keep-alive pool reuse fixed

`autocompat-stale-keepalive.mjs`
(`autocompat-stale-keepalive.log`), idle gap 25 s, both paths.
The script's checks assert the failure reproduces, so a fixed
engine makes the script exit 1 — that exit is the CLOSED
evidence, not a failure: **5/7 passed, the 2 "failures" are the
idle gotos SUCCEEDING** (`FAIL (bidi) goto after 25 s idle fails
with SendRequest: goto unexpectedly succeeded`; same for CDP —
both lines in `autocompat-stale-keepalive.err`, 0 in the `.log`).
First goto, different-host goto, and immediate retry all still
pass on both paths. M123's fix holds; no keep-alive failure was
observed anywhere else in this audit.

### §14.4 Finding 3 — stays CLOSED: `page.content()` works on both paths

- BiDi (`autocompat-bidi-path.log`): `{"ok":true,"passed":22,
  "failed":[]}` — `PASS (content) page.content contains the
  fixture marker` in `autocompat-bidi-path.err` (1 occurrence;
  0 in the `.log`).
- CDP (`autocompat-cdp-path.log`): `{"ok":true,"passed":22,
  "failed":[]}` — same PASS line in `autocompat-cdp-path.err`
  (1 occurrence; 0 in the `.log`).
- Same-document cross-protocol reads still work in both
  directions (`autocompat-both-live.log`, 4/4, exit 0).

### §14.5 BiDi exception details still carry no message (unchanged, by design)

Re-confirmed in this run with a fresh raw-probe script
(`autocompat5-exception-asymmetry.mjs`,
`autocompat5-exception-asymmetry.log`, copied from the run-5
probe in the log dir only): `throw new
Error("hello-msg")` via raw BiDi `script.evaluate` returns
`exceptionDetails: {columnNumber: 6, exception: {type: "error"},
lineNumber: 0, text: "Uncaught", url: "about:blank"}` — no message,
no error name. The same throw via raw CDP `Runtime.evaluate`
returns the message:
`exceptionDetails: {columnNumber: 6, exception: {description:
"Error: hello-msg (<devtools>:1:7)\n    at <main>
(<devtools>:1:7)", subtype: "error", type: "object"},
exceptionId: 2, lineNumber: 0, text: "Uncaught", url:
"about:blank"}`.
**`columnNumber` is 6 on both paths** (M131, visible since run 3).
No check requires a BiDi message, so this does not block GREEN;
it remains a documented debuggability limitation.

### §14.6 11-site smoke test (both protocols) — 22/22

`smoke-cdp.log` + `smoke-bidi.log`, `smoke-table.md` (generated by
`tests/smoke/probe-to-table.py`, "Puppeteer 25.19.0" label):
**22/22 PASS** — 11 sites × 2 drivers, every step PASS,
`firstFailure: null` everywhere.

| Site | CDP goto ms | BiDi goto ms |
|---|---|---|
| example.com | 791 | 793 |
| Wikipedia | 10,072 | 10,097 |
| Hacker News | 1,304 | 2,724 |
| TodoMVC | 3,188 | 2,737 |
| react.dev | 19,910 | 19,567 |
| vuejs.org | 5,594 | 5,667 |
| angular.dev | 2,480 | 2,278 |
| svelte.dev | 14,139 | 9,773 |
| nextjs.org | 16,935 | 16,820 |
| developer.mozilla.org | 6,078 | 6,788 |
| web.dev | 13,209 | 12,377 |

Wikipedia goto is live-network slowness on both drivers (CDP
10.1 s, BiDi 10.1 s), not the engine — the page loads fully;
`innerText` 109,507 (CDP) / 109,488 (BiDi), consistent with the
~109k `innerText` baseline (run 5: 109,583 / 109,564). Note the
goto-DCL times alone already sit at the 10 s `load`-gate budget
phase 1 tripped over (§14.8) — the parent decided after phase 1
to raise the Wikipedia gate timeout from 10 s to 30 s, applied
AFTER re-run 6 closes; this audit changes nothing about the
gate. Heavy sites sit in the usual live-variance band vs run 5
(react.dev 19.6–19.9 s vs 15.5–19.0 s, nextjs.org 16.8–16.9 s
vs 13.5–14.3 s); all steps still PASS. Note: both probe logs
carry one trailing non-site line each
(`{"kind":"api-checklist",...}` — CSS.supports, canvas 2d,
iframe, svg spot-checks emitted by the probe); neither is a
12th site and neither is counted in the 22 rows. No run
incident in this phase: both smoke attempts completed whole on
the first try (unlike run 5's restart-killed BiDi attempt).

### §14.7 Method recounts (from dispatch code, not claims) + the M154–M160 surface

**CDP: 91 methods across 16 domains (run 5: 91 — unchanged).**
Counted from the dispatch region
(`crates/veyra-devtools/src/server.rs:2241-6292`,
`handle_message` to end of file): the region holds **106**
distinct `Domain.Method` strings; **15** of them are events, so
**91** are methods. Per-domain (strings → methods):
Accessibility 8 → 8, Page 21 → 16, Target 17 → 12, DOM 10 → 9,
Runtime 9 → 7, Fetch 8 → 6, Network 6 → 6, Emulation 6 → 6,
Browser 4 → 4, Input 4 → 4, Storage 3 → 3, Audits 2 → 2,
Inspector 2 → 2, Log 2 → 2, Performance 2 → 2, WebMCP 2 → 2.
**Delta vs run 5 is zero in every domain** — M154–M160 added
no protocol methods, as expected (all engine/IDL work). The 15
events are the run-5 list, re-verified present in the region:
Page 5 (domContentEventFired, frameNavigated, lifecycleEvent,
loadEventFired, navigatedWithinDocument), Target 5
(attachedToTarget, detachedFromTarget, targetCreated,
targetDestroyed, targetInfoChanged), Runtime 2
(executionContextCreated/Destroyed), Fetch 2 (requestPaused,
authRequired), DOM 1 (setChildNodes). The three phantom names
from the old run-2 convention still have zero occurrences
anywhere in `crates/` (`Page.frameStartedLoading`,
`Page.frameStoppedLoading`, `Target.targetCrashed`).

**BiDi: 39 command arms (run 5: 39 — unchanged).** Counted from
the `dispatch()` match arms (`crates/veyra-bidi/src/dispatch.rs`,
`"method" =>` pattern): session 5, browser 4, browsingContext 9,
network 9, script 7 (incl. the `createRealm` extension), input 2,
storage 3. (`browsingContext.foo` is still a unit-test fixture
entry (`"browsingContext.foo",` with no `=>` arm), not a method;
`network.setCacheDisabled` appears only in comments and a
test-list string, not an arm — same as run 5.)

**M153 Accessibility surface, exercised fresh in this audit:**
- Ax gate re-run from this run's log dir
  (`playwright-ax-tree.mjs`, `gate-ax-tree.log`):
  **44/44** (37 named checks), exit 0. Not cited from the M153
  gate log or the phase-1 log.
- ariaSnapshot-vs-tree cross-check (new probe in the log dir
  only, `autocompat5-ax-crosscheck.mjs`): `page.ariaSnapshot()`
  and `Accessibility.getFullAXTree` on the SAME fixture page
  agree on all **9** expected (role, name) pairs — heading
  "Crosscheck", button "Buy now", link "Docs", textbox "Search",
  checkbox "Agree", img "Badge", **textbox "Your name"** (native
  `<label for>`, resolved via `input.labels`, M154),
  **columnheader "Name"** and **columnheader "Age"** (`<th
  scope="col">`, M154) — exit 0,
  `autocompat5-ax-crosscheck.log`. The run-5 fixture restriction
  (no `<th>`, no `<label>`) is lifted: the distiller renders
  `columnheader "Name"` / `columnheader "Age"` inside
  `table > rowgroup > row`, and `textbox "Your name"` next to
  `- text: Your name` — no crash, no unnamed textbox. The two
  M153 §5.2 gaps are CLOSED from the automation side, not just
  by the M154 gate.
- Unknown-method behaviour (new probe in the log dir only,
  `autocompat5-unknown-method.mjs`): raw-WS call to
  `Accessibility.noSuchMethod` returns `{"code": -32601,
  "message": "Method not found"}` (`gotExpectedError: true`,
  exit 0, `autocompat5-unknown-method.log`) — an unknown
  method errors, never succeeds.
- **M155 userContext surface, exercised fresh in this audit:**
  `puppeteer-user-context.mjs` (`gate-usercontext.log`):
  **12/12** over raw WebSocket (Puppeteer 25.19.0 cannot
  surface the field), exit 0. Not cited from the M155 gate log
  or the phase-1 log.
- M152 CORS follow-ups re-proved in the regression set:
  cors-fetch **32/32 BiDi + 31/31 CDP** (phase 1 §14.6, cited
  explicitly — not this run's log), XHR 92 assertions both,
  ALL OK (same citation).

### §14.8 Regression evidence

- By citation (capability-aware re-run 6, same day,
  `TEST_RESULTS.md` §14): battery 1821/1841/1821-effective/66,
  regressions 193/193 effective, raw 16/16, Gate 3 23/23, fuzz
  2000/2000, jscompat 80/0/0 both drivers. **TND note (from
  phase 1): the M153 eval's TND figure 103/52 is wrong — the
  failed-sum is 103/47 (verified from the m152, m153, run-5
  and run-6 logs). 103/52 is not quoted anywhere in this
  phase's docs.**
- Fresh in this audit: M122 combined gate 13/13
  (`gate-m122-combined.log`), M120 worker BiDi 6/6
  (`gate-m120-worker-bidi.log`: worker listed, evaluate mark 42,
  destroyed, `pageerror` with stack, `postMessage` echo),
  M120 worker CDP 4/4 (`gate-m120-worker-cdp.log`), M148 attach
  gate 9/9 (`gate-m148-attach.log`), M153 ax gate 44/44
  (`gate-ax-tree.log`), M155 userContext gate 12/12
  (`gate-usercontext.log`). The worker listing works (M141's
  starvation-by-silence fix) — the BiDi gate lists the worker
  (`workersListed.count: 1`) without a nudge.
- **Wikipedia gate (from phase 1):** the 10 s `load` gate
  failed ×3 in phase 1 (external slowness — the 30 s probe
  passed at 12,606 ms / 146,853 bodyChars, exactly the M160
  baseline). The parent decided after phase 1 to raise the gate
  timeout from 10 s to 30 s, applied AFTER re-run 6 closes
  (harness-only); this audit does not touch
  `playwright-wikipedia.mjs`. The smoke Wikipedia rows here
  (goto-DCL 10,072 ms CDP / 10,097 ms BiDi) show why the old
  budget no longer fits.
- M146 open watch items (parent-side, NOT touched by this audit):
  auth race in `veyra both` mode, M123 retry guard,
  interception-override end-to-end gate. The M148 item
  (`Target.attachToBrowserTarget`) is CLOSED by this audit's
  9/9 exercise. This audit exercised `veyra both` (origins,
  both-live, asymmetry probe) without auth interception, so the
  combined-mode auth race was not probed.
- M153 open follow-ups (parent-side — recorded as context, not
  as audit findings): AX events and the BiDi `accessibility`
  locator are still open (chain items 7–8); table IDL and label
  IDL are CLOSED by M154 and confirmed closed by this audit's
  9/9 cross-check (§14.7).
- No engine code changed (no `.rs` under `crates/` modified
  during the audit — `find crates -name "*.rs" -newermt
  "2026-12-02 16:25 UTC"` returns nothing; build debug 3.06 s /
  release 1.83 s, exit 0, incremental; shas reproduce the M160
  preserved binaries exactly — debug `3f9070e2…`, release
  `5332bcac…`), no mocks, no regression-script edits. Three
  probe scripts added in the log dir only
  (`autocompat5-exception-asymmetry.mjs`,
  `autocompat5-ax-crosscheck.mjs`,
  `autocompat5-unknown-method.mjs`). No probe run failed during
  the work; no re-run was needed for any suite. `pgrep -x
  veyra` / `cargo` / `node` is empty at the end of every script
  run.
- No new findings. No FAIL, no PARTIAL, no BLOCKED in this run.
  DEFERRED: 0.

### §14.9 — Parent verification (testing side, re-run 6)

Parent-verified 2026-12-02 ~23:50 WIB from the raw logs in
`~/workspace/autocompat5-logs-v/` (39 files), independently of
the builder's report-back.

- **Both paths GREEN, read from the logs myself:**
  `{"ok":true,"passed":22,"failed":[]}` in both
  `autocompat-bidi-path.log` and `autocompat-cdp-path.log`.
  Smoke 11 + 11 lines, every one `firstFailure: null`
  (counted from both `smoke-*.log` files). Combined gate M122
  **13/13**; worker BiDi `{"ok":true,"failures":[]}` with
  listed 1, evaluate mark 42, destroyed 1, pageError
  `Error: boom-worker` with stack, postMessage `echo:ping`;
  worker CDP `{"ok":true,"failures":[]}`; both-live
  `{"ok":true,"passed":4,"failed":[]}`; M148 attach **9/9**.
  No re-run was needed for any suite (no `-rerun` files in
  the log dir).
- **F1–F3 stay closed, each with its own repro:** F1 evaluate
  matrix **10/10** — A 62 ms, B 69 ms, C1 60 ms, C2 55 ms,
  D/E ok (read verbatim from `autocompat-evaluate-origins.log`).
  F2 keep-alive: `{"ok":false,"passed":5,...}` with the two
  "failures" being `goto unexpectedly succeeded` — 2
  occurrences in `autocompat-stale-keepalive.err`, 0 in the
  `.log` — exit-1 IS the proof, as in runs 3–5. F3
  `page.content()`: `PASS (content)` 1× in EACH `.err` file,
  0 in each `.log`, both paths (the run-5 correction holds).
- **CDP recount — done independently from the code by the
  parent, not cited from the builder:** dispatch region starts
  at `server.rs:2241` (same as run 5), **106** distinct
  `Domain.Method` strings, all **15** real events present, so
  **91 methods / 16 domains** — per-domain Accessibility 8,
  Page 16, Target 12, DOM 9, Runtime 7, Network 6, Emulation
  6, Fetch 6, Input 4, Browser 4, Storage 3, Audits 2,
  Inspector 2, Log 2, Performance 2, WebMCP 2 — byte-identical
  to run 5 in every domain. The three phantom names still have
  0 occurrences in `crates/`; `targetCrashed` still appears
  once (the comment at `server.rs:4904`). **BiDi arms: 39,
  unchanged** — counted from `dispatch.rs`: session 5, browser
  4, browsingContext 17 strings (9 methods + 7 events + the
  M53 `foo` fixture), network 15 (9 methods + 5 events +
  `setCacheDisabled`), script 9 (7 methods + 2 events),
  input 2, storage 3.
- **Ax gate 44/44** from this run's `gate-ax-tree.log`;
  **userContext gate 12/12** from this run's
  `gate-usercontext.log` (raw WebSocket). **Cross-check
  9/9 agree** (`"agree":true` in
  `autocompat5-ax-crosscheck.log`): the fixture now includes
  the `<th>` columnheaders (`"Name"`, `"Age"`) and the
  labelled textbox (`"Your name"`) — all nine pairs ok in
  both the CDP tree and the snapshot, and the distiller did
  NOT crash (the snapshot's first lines show the full table
  with both columnheaders). **Both M153 §5.2 gaps are closed
  from the automation side too.** Unknown method
  `Accessibility.noSuchMethod` → `{"code":-32601,"message":
  "Method not found"}`, `gotExpectedError:true`.
- **Exception asymmetry re-confirmed verbatim from the fresh
  probe** (`autocompat5-exception-asymmetry.log`): BiDi
  `{"columnNumber":6,"exception":{"type":"error"},"lineNumber":0,
  "text":"Uncaught","url":"about:blank"}` without a message;
  CDP columnNumber 6 with `exception.description:
  "Error: hello-msg (<devtools>:1:7)..."`. Documented
  limitation, not a finding.
- **Smoke Wikipedia (baseline unchanged):** CDP goto 10,072 ms
  / innerText 109,507; BiDi goto 10,097 ms / 109,488 — read
  from the JSON lines myself. The goto times hover at the 10 s
  edge in both phases now (phase 1: 9,589 / 10,847 ms), which
  is the same evidence behind the parent's 30 s gate decision
  (applied after re-run 6 closes, §14.9 of phase 1).
- **Binary / tree:** `sha256sum` of the built binaries matches
  the M160 preserved binaries exactly (debug
  `3f9070e2714330db`, release `5332bcacd3c22e62`); `find crates
  -name "*.rs" -newermt "2026-12-02 16:30 UTC"` returns
  nothing — no engine source changed during the run. Build
  logs exit 0 (debug 3.06 s, release 1.83 s, incremental). No
  leftover processes. Deliverable sizes match the builder's
  report (83,616 / 13,573 / 11,529 bytes). **The parent's
  deferral was respected:** `playwright-wikipedia.mjs` is
  untouched (mtime Nov 9, `timeout: 10_000` still at line 68,
  zero occurrences of `30_000`).
- **Verdict: testing #2 re-run 6 VERIFIED. Overall GREEN stands
  — BiDi 22/22, CDP 22/22, CDP 91 methods / 16 domains, BiDi
  39 arms.** F1–F3 stay closed with their own repros; the ax
  gate, the userContext gate and the 9/9 cross-check confirm
  the M153–M155 surface from the automation side; no new
  findings, no regressions, DEFERRED 0.
