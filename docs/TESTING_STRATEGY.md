# TESTING STRATEGY — Veyra (capability-aware)

How Veyra is tested, what is tested, and what is deliberately NOT tested yet.
Companion documents: `TEST_CAPABILITY_MATRIX.md` (what exists, with source
evidence) and `TEST_RESULTS.md` (what ran, with numbers and log paths).

Rule 0 (El's spec, 2026-11-21): **test what exists, verify what works, defer
what doesn't exist yet, never fake compatibility.** A feature that is not
implemented is not a test failure. No mocks. No engine changes to make a test
pass. No VERIFIED from source alone.

## 1. Test layers (in the order they run)

| # | Layer | What it proves | Runner |
|---|---|---|---|
| 0 | Build | Debug + release binaries compile (`cargo build --offline`) | `cargo build --offline` (+ `--release`) |
| 1 | Battery (unit) | Per-crate `#[test]` suites: default, real-text, no-default-features, JS stub, true-no-default; M11 style/geometry hash tripwires; fuzz 2000/seed 42 | `~/workspace/testcap-logs-v/run-battery.sh` (`--no-fail-fast`) |
| 2 | Regressions (Gate 1+2) | Every existing CDP + BiDi gate script (`playwright-*.mjs`, `cdp-*.mjs`, `puppeteer-*.mjs`, named raw scripts) | `~/workspace/testcap-logs-v/run-regressions.sh` |
| 3 | Raw BiDi | Raw-WebSocket BiDi scripts (network, input, realms, preload) | `~/workspace/testcap-logs-v/run-raw.sh` |
| 4 | Gate 3 | CDP input scripts + BiDi network/form scripts, unmodified | `~/workspace/testcap-logs-v/run-gate3.sh` |
| 5 | Smoke (11 sites × 2 drivers) | Real-site goto/load/title/body/screenshot | `playwright-modern-probe.mjs` + `puppeteer-modern-probe-bidi.mjs` (§4) |
| 6 | Wikipedia heavy probe | Large-document DOM/text/memory/time, separate from smoke | `playwright-wikipedia.mjs` + `audit-rss` (§5) |
| 7 | M111 capability gates | Sandbox-model behaviors (§3.5 of the plan) | New `testcap-*.mjs` scripts (§6) |
| 8 | Benchmarks | Navigation/parse/style/screenshot latency + memory, local fixtures only | `goto-timing.mjs`, `latency-bench.mjs`, `veyra bench` (§7) |

Suites run SEQUENTIALLY — never two cargo runs at once. Every `cargo`
invocation is prefixed with `export PATH="$HOME/.cargo/bin:$PATH"` and
`cd ~/workspace/veyra` in the same command (each `muse.exec` is a fresh shell).
Gate scripts do NOT rebuild the binary — build first (layer 0).

## 2. Capability categories (A–F) and scope rules

### A. HTML & DOM

Audit first, then test only what the source has: tokenization, tree
construction, document/element creation, traversal, serialization, namespaces,
event propagation, MutationObserver, innerText, Range/Selection/TreeWalker,
XPath Tier 1, `Element.style`, `matches`/`closest`, GlobalEventHandlers.

Scope rules:

- No assertions on `document.write`, shadow DOM, `<iframe>` sub-frames, or
  template insertion modes — all NOT_IMPLEMENTED / PARTIAL (matrix §1).
- M153 DOM gaps — CLOSED by M154, verified in run 6
  (`TEST_RESULTS.md` §14.1/§14.6): `<th>` table-structure IDL is
  present, so Playwright's ariaSnapshot distiller no longer crashes
  on `<th>` (M154 gate oracle checks 28–30 pass on the new binary,
  fail on the old one with the pinned `TypeError`); `input.labels` /
  `label.control` / `label.htmlFor` are VERIFIED (M154 gate checks
  16–27 + CDP oracles 28–30). Distiller runs over tables with `<th>`
  and label-API assertions are now safe — cite the M154 gate
  scripts, not the old "recorded, not fixed" note.
- Serialization assertions compare against the serializer in
  `veyra-dom/src/serialize.rs`, not against Chrome's.
- Event tests assert the documented dispatch order (capture top-down, target
  in registration order, bubble bottom-up) from `veyra-dom/src/event.rs`.

### B. CSS

Test only what the source has: tokenizer, parser, selector parsing/matching,
cascade, inheritance, custom properties, `var()` resolution, inline style,
stylesheet collection, `@media`, `calc()`, `CSS.supports()`.

Scope rules:

- NO layout, painting, or visual-rendering assertions in this category —
  those belong to §7 (layout/paint), and only where that implementation exists.
- `@import` is PARTIAL (parsed, never fetched): assert the parse, never the load.
- `position: sticky` is PARTIAL (behaves as `relative`): assert the fallback,
  never sticking.
- `overflow-wrap`, `<base>`, `srcset`, RTL are NOT_IMPLEMENTED: no tests,
  matrix rows only.

### C. JavaScript (Boa 0.22.0)

Runtime exists — test it, but only against what Boa + the bindings actually do:
parsing, execution, DOM integration, events, Promise, async/await, modules
(same-origin), timers, `requestAnimationFrame`, `performance.now`.

Scope rules:

- No JS compatibility suite is run against the full web-platform surface.
  Boa's own Test262 figure (95.60%) is Boa's, not Veyra's; Veyra's measured
  number is the Test262 module-code subset 581/582 (M10).
- WASM, `ShadowRealm`, `TextEncoder`/`Decoder`, `ResizeObserver`,
  import maps are NOT_IMPLEMENTED: no tests, matrix rows only.
- Timer assertions never gate on a lower bound: a 50 ms timer can resolve in
  2–7 ms (clock staleness, M111 named follow-up). Assert the value, measure the
  elapsed time, do not fail on earliness.

### D. Resource loading

Test only what exists: URL parsing, navigation, HTTP(S) requests, response
handling + caps, document/stylesheet/script loading, concurrent fetch,
preload scanning, HTTP cache, cookies, interception, Basic/Digest auth.

Scope rules:

- CORS Tier 1 (`fetch()`, M138) + Tier 2 (module loader, M142) +
  Tier 3 (M151) + the credentials channel (M140) are IMPLEMENTED and
  gated (`puppeteer-cors-fetch-bidi.mjs` 32/32,
  `playwright-cors-fetch.mjs` 31/31;
  `puppeteer-cross-origin-modules-bidi.mjs` 19/19,
  `playwright-cross-origin-modules.mjs` 18/18;
  `puppeteer-credentials-bidi.mjs` / `playwright-credentials.mjs` 9/9;
  redirect header hygiene M145 rides the cors-fetch gates; XHR
  cross-origin via real CORS is gated by `puppeteer-xhr-bidi.mjs` /
  `cdp-xhr.mjs` (92 assertions each, all OK); `fetch()` `no-cors` →
  opaque rides the cors-fetch gates). M152 follow-up (CLOSED):
  `Response.redirected` + `Response.clone()` ride the cors-fetch
  gates (checks 27–31); XHR `setRequestHeader` silently drops
  forbidden names (XHR §3.5.2 step 5, gated by the XHR logs); M144
  §5.3 CLOSED as a non-gap (no code; pinned by cors-fetch check
  32/31, DEFAULT credentials). HTTP/3, proxy, service worker,
  `blob:` URLs are NOT_IMPLEMENTED: no tests.
- Interception pause is a consumption gate, not streaming — tests assert the
  decision behavior, never streaming.
- TLS failures (e.g. self-signed, verify code 18) are correct rejections,
  not engine failures.

### E. Browser APIs

Each API is tested only after its implementation is audited (matrix §5):
`URL`, `URLSearchParams`, History, `fetch`, XHR (async only), `localStorage`,
`sessionStorage`, IndexedDB, WebSocket, MutationObserver, `crypto`,
Canvas 2D, SVG creation, FormData, Blob, `AbortController`, `FileReader`,
`IntersectionObserver` (minimal), `location`, scrolling, forms,
`Worker` (M120, Tier 1: same-thread, `postMessage` JSON-only,
`fetch`/`importScripts`/nested worker out of Tier 1).

Scope rules:

- Sync XHR always throws (deliberate): assert the throw, never a response.
- IndexedDB is PARTIAL: cursor `advance()`/`delete()`/`update()`,
  `onversionchange`, `deleteObjectStore` scope are unaudited — no tests for
  them until audited.
- Canvas 2D is Tier 1; `getContext('webgl')` returning `null` is correct.
- `IntersectionObserver` is a minimal subset (it exists so Puppeteer's
  `page.click` works): assert the subset, never full observation semantics.

### F. Automation & WebDriver BiDi

Test only commands and events that exist (matrix §6): 39 BiDi commands
(38 spec-shaped + 1 Veyra `createRealm` extension, said explicitly everywhere)
and the CDP arms listed in the matrix.

Scope rules:

- Never assume a whole Playwright API works because BiDi exists. Playwright
  1.65.0 cannot attach to an arbitrary BiDi endpoint (BLOCKED, Playwright-side).
- `input.setFiles`, `network.addDataCollector`, BiDi `network.setCacheDisabled`
  are NOT_IMPLEMENTED (the last by design — no such spec command).
- Puppeteer 25.19.0 (pinned M149) has no API for `continueResponse`: that path is gated
  raw-BiDi only.
- The CDP cross-driver sandbox read (BiDi sandbox → CDP read) is BLOCKED:
  there is no CDP addressing for BiDi sandbox realms. The old reason
  (separate processes) is gone under `veyra both` (M122): document-realm
  cross-protocol reads work there (gate 13/13). It is recorded as BLOCKED,
  never as a failure.
- Combined server (`veyra both`, M122): one process, one `EngineActor`,
  two loopback listeners; cross-protocol visibility + evaluate + events;
  close from either side kills the process. Gate:
  `puppeteer-combined-bidi-cdp.mjs` (13/13).
- CDP auth stage (M146, CDP-server only): `Fetch.authRequired` +
  `Fetch.continueWithAuth`, gated by `playwright-network-auth.mjs`
  (8/8); no engine/BiDi change. M150: the gate's phases now run
  through `context.newCDPSession(page)` (M148) instead of the
  raw-WebSocket workaround — but the three error checks stay raw-WS,
  because `CDPSession.send` discards numeric error codes and only a
  raw client can assert `-32602` (durable rule: any gate asserting a
  CDP error code needs raw WS). Open watch items from the M146 eval:
  the combined-server (`veyra both`) auth race and the M123 retry
  guard / interception-override end-to-end gate — neither is a test
  in this strategy yet; if a run needs one, add the gate first and
  record it, do not assert the behaviour from the M146 code.
  **CLOSED by M148:** `Target.attachToBrowserTarget`
  (`playwright-target-attach-browser.mjs`, 9/9, CDP-only).
- Accessibility domain (M153, CDP-only, Tier 1): the engine computes
  a real AX tree (`ax.rs` `build_ax_tree()` — HTML-AAM roles, AccName
  1.2 names, Tier 1 properties, pruning; stateless rebuild,
  deterministic ids) exposed through 8 CDP methods (`enable`,
  `disable`, `getPartialAXTree`, `getFullAXTree`, `getRootAXNode`,
  `getAXNodeAndAncestors`, `getChildAXNodes`, `queryAXTree`), gated by
  `playwright-ax-tree.mjs` (44/44, 37 named checks). No geometry, no
  AX events, no BiDi `accessibility` locator (M153 follow-ups). The
  negative control (M151 binary) passes 2/44 by design (check 13
  display:none vacuously, check 37 ariaSnapshot oracle) — negctl
  lives with the milestone, not the re-run.
- **M122 known limitation — CLOSED by M130.** Playwright
  `page.evaluate` used to HANG on late-attached tabs (a tab whose
  navigation/frame Playwright never saw: pre-existing blank tab, or a
  tab navigated via BiDi). Proven by the parent with a 20 s watchdog
  against plain `veyra devtools` and `veyra both`; the same tab
  navigated by Playwright itself worked. M130 fixed the CDP
  attach/event-replay path; gate `playwright-evaluate-preexisting.mjs`
  passes 8/8 (re-proven in run 3). If a run hits the hang again,
  record it as a finding — do NOT silently avoid those tabs, and do
  NOT work around it by navigating everything through Playwright
  first. For BiDi→CDP reads use raw CDP `Runtime.evaluate` (which
  works) and note the difference.
- M121 sync delivery: a sandbox dispatch runs the main realm's listeners
  for the same (node, type, phase) INSIDE the same walk (merged walk,
  sandbox-first per node/phase); the M111–M113 drain is deleted — do not
  assert deferred-only behavior for node dispatches.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## 3. Classification and CI policy

Every test carries exactly one status:

| Status | Meaning |
|---|---|
| PASS | The feature ran and behaved as specified |
| FAIL | The feature exists but behaved otherwise — a real regression or bug |
| SKIP | Cannot run for an external reason (no network, site down, infra) |
| DEFERRED | The feature is not implemented — not a failure, not a pass |
| BLOCKED | Planned or partially present, but a dependency blocks testing |

Rules:

- DEFERRED is neither PASS nor FAIL. CI never fails because of DEFERRED.
  The DEFERRED count is still reported in every run so capability growth stays
  visible.
- A FAIL on a previously PASS feature is a regression and must be reported
  with the log path. A FAIL on a first-time test is a bug report, not a reason
  to change the engine to make the test pass.
- SKIP must name the external cause (e.g. `network: DNS timeout 10s`).
  A site failing for external reasons is distinguished from an engine failure.
- A successful screenshot is NOT a claim of correct rendering.

### Required vs deferred sets

- **Required:** all valid regression tests (layers 1–4, incl. the
  M113–M146 gates that ride the regressions glob), the 11-site smoke
  baseline (layer 5), the Wikipedia probe (layer 6), the capability
  gates (layer 7, incl. the M112-corrected deferred-handlers gate),
  and benchmarks that have a recorded baseline (layer 8).
- **Deferred:** every matrix row with status NOT_IMPLEMENTED / DEFERRED /
  BLOCKED, and any test whose supporting implementation does not exist yet.

## 4. Smoke test — 11 websites × 2 drivers

Sites (exact, do not change): `example.com`, `en.wikipedia.org/wiki/Internet`,
`news.ycombinator.com`, `todomvc.com`, `react.dev`, `vuejs.org`,
`angular.dev`, `svelte.dev`, `nextjs.org`, `developer.mozilla.org`,
`web.dev`.

Reuse the existing probe scripts (do not rewrite):

- CDP: `crates/veyra-devtools/tests/client/playwright-modern-probe.mjs`
  (goto 60 s, load 30 s, per-site JSON on stdout, exit 0 = all attempted).
- BiDi: `crates/veyra-bidi/tests/client/puppeteer-modern-probe-bidi.mjs`
  (same shape, Puppeteer over BiDi).

Per site × driver the runner records: goto, load, title readable, body
present and non-empty, screenshot taken — as PASS / FAIL / BLOCKED, plus the
error and diagnostics when anything fails. The table lives in
`TEST_RESULTS.md` §3 with the exact format from El's spec:

`Website | Driver | Goto | Load | Title | Body | Screenshot | Result`

A thin converter (`tests/smoke/probe-to-table.py`, §8) turns the probes'
JSON lines into that table; it changes no probe behavior.

## 5. Wikipedia heavy page probe (separate from smoke)

- Script: `crates/veyra-devtools/tests/client/playwright-wikipedia.mjs`
  (CDP goto, 10 s gate — the number is reported, the 5 s "informative
  target" is not a pass/fail line).
- Baseline (do NOT change without documenting it): ~109,000 = `innerText`
  (measured 109,493 BiDi / 109,512 CDP in run 1 smoke logs),
  ~146,000 = `textContent` (measured 146,731 in run 1 probe log).
- Reported separately: document size, DOM construction, large-text
  processing, memory (RSS/peak via `audit-rss-server.mjs` where available),
  processing time. Its numbers are never merged into the smoke table.

## 6. M111 capability gates (new in this task)

New scripts under the existing client test dirs, following existing naming and
scaffolding (spawn server `--port 0`, kill in `finally`, exit 0 = all
assertions passed, exit 1 = failure with message on stderr):

| Script | Covers (plan §3.5) |
|---|---|
| `crates/veyra-bidi/tests/client/testcap-sandbox-observer-bidi.mjs` | (5) `MutationObserver` cross-realm (shared mutation log) |
| `crates/veyra-bidi/tests/client/testcap-sandbox-deferred-handlers-bidi.mjs` | (7) inline `on*` from sandbox runs in main but DEFERRED; (8a-sync) main `addEventListener` silent INSIDE the sandbox walk, (8a-deferred) fires deferred in the drain replay — CORRECTED in M112 (the old (8a) expectation was wrong, not the engine; see TEST_RESULTS §9) |
| `crates/veyra-bidi/tests/client/testcap-select-onchange-bidi.mjs` | (9) `page.select` + inline `onchange`; `waitForSelector` (mutation + interval polling); second navigation |

Already covered by M111's own gates (re-run, not rewritten): (1) global
isolation both directions, (2) two sandboxes separate, (3) shared DOM,
(4) `createRealm` + `realmCreated` with `sandbox`, (6) `awaitPromise` ticks
all runtimes — `puppeteer-sandbox-realms-bidi.mjs` (BiDi) and
`playwright-sandbox-realms.mjs` (CDP-side contract). The three testcap
scripts are permanent regressions since M112 (they ride the regressions
glob). The M113–M122 gates ride the same glob and are re-run, not
rewritten: `puppeteer-window-dispatch-bidi.mjs` (M113, 6/6),
`puppeteer-timer-clock-bidi.mjs` (M114, 5/5),
`puppeteer-run-scripts-order-bidi.mjs` (M115, 8/8),
`puppeteer-first-use-bidi.mjs` (M116 tripwire, 5/5, NO-WIN),
`puppeteer-module-identity-bidi.mjs` (M118, 5/5),
`puppeteer-onload-unification-bidi.mjs` (M119, 9/9),
`puppeteer-worker-realms-bidi.mjs` (M120, 6/6),
`puppeteer-sync-delivery-bidi.mjs` (M121, 14/14),
`puppeteer-combined-bidi-cdp.mjs` (M122, 13/13). The M123–M146 gates
ride the same glob and are re-run, not rewritten:
`puppeteer-stale-keepalive-bidi.mjs` (M123, 8/8),
`puppeteer-url-href-bidi.mjs` (M124, 9/9),
`puppeteer-location-href-bidi.mjs` (M125, 8/8),
`puppeteer-click-focus-bidi.mjs` (M126, 9/9),
`puppeteer-g2-race-bidi.mjs` (M127, 5/5),
`puppeteer-window-onerror-bidi.mjs` (M128, 7/7),
`puppeteer-page-content-bidi.mjs` (M129, 7/7),
`playwright-evaluate-preexisting.mjs` (M130, 8/8, CDP),
`raw-exception-line-col-bidi.mjs` + `raw-exception-line-col-cdp.mjs`
(M131, 6/6 each), `puppeteer-class-list-bidi.mjs` (M132, 16/16),
`puppeteer-first-element-child-bidi.mjs` (M133, 10/10),
`puppeteer-navigator-user-agent-bidi.mjs` (M134, 8/8),
`puppeteer-import-meta-resolve-bidi.mjs` (M135, 8/8),
`puppeteer-import-maps-bidi.mjs` (M136, 8/8),
`puppeteer-cross-origin-modules-bidi.mjs` (M137/M142/M143/M144, 19/19),
`puppeteer-cors-fetch-bidi.mjs` (M138/M145/M151, 26/26),
`playwright-cors-fetch.mjs` (M138/M145/M151, 25/25),
`puppeteer-followup-m139-bidi.mjs` (M139, 12/12),
`puppeteer-credentials-bidi.mjs` (M140, 9/9),
`puppeteer-worker-silence-bidi.mjs` (M141, flake fix),
`playwright-network-auth.mjs` (M146, 8/8, CDP-only — CDP-surface,
not an engine capability, and NOT flipped to VERIFIED; M150: phases
now via `newCDPSession`, 3 error checks stay raw-WS); the M147–M151
gates ride the same glob and are re-run, not rewritten:
`puppeteer-five-gaps-bidi.mjs` / `playwright-five-gaps-cdp.mjs`
(M147, 48/48 both), `playwright-timezone-cdp.mjs` (M147, 15/15,
CDP-only — 12 via `newCDPSession`, 3 error checks raw-WS),
`playwright-windows1252-cdp.mjs` (M147, 6/6, CDP-only),
`playwright-target-attach-browser.mjs` (M148, 9/9, CDP-only —
CDP-surface, NOT flipped to VERIFIED),
`puppeteer-xhr-bidi.mjs` / `cdp-xhr.mjs` (M151, 18/18 both).
Puppeteer is pinned to 25.19.0 (M149). Raw:
`raw-session-preload-bidi.mjs` (M117, 6 assertions),
`raw-worker-realms-bidi.mjs` (M120, 6/6),
`raw-sync-delivery-bidi.mjs` (M121, 14/14); CDP:
`playwright-worker-cdp.mjs` (M120, 4/4).

## 7. Benchmarks (only for operations that exist)

- Navigation latency, HTML parse time, DOM construction/traversal time, CSS
  parse time, style computation time, screenshot latency, peak memory, idle
  memory (only if validly measurable).
- Reuse `crates/veyra-cli/src/bench.rs` (`veyra bench`), `goto-timing.mjs`
  (median of 7, local fixtures, optional `--live` Wikipedia reference column
  — never a gate number), and `latency-bench.mjs`.
- Record per benchmark: hardware, OS, kernel, build profile, compiler
  version, test config, input size, repetitions, mean + median, peak memory.
- No invented numbers. No cross-configuration comparisons. Chromium
  comparison is optional and never a pass criterion.
- Harness lesson (M93): the goto-timing reconcile must stay ≥90%; a
  benchmark whose reconcile falls below that is reported as unreliable, not
  as a number.

## 8. Automatic capability gating

Mechanism: `tests/smoke/gate-capability.py` + this section.

State file: `docs/TEST_CAPABILITY_STATE.json` — one entry per matrix feature:
`{ "feature": "<name>", "status": "<status>", "since": "<milestone>",
"test": "<runnable test>", "last_run": "<log path>", "last_result": "<PASS|FAIL|SKIP|DEFERRED|BLOCKED>" }`.

Transition rule (a feature flips NOT_IMPLEMENTED → IMPLEMENTED only after
all seven steps, in order):

1. Audit the implementation (read the source; cite file + symbol).
2. Determine the relevant tests.
3. Verify the prerequisites (driver, fixture, binary).
4. Activate the test (move it from the deferred set to the required set).
5. Run the test.
6. Record the result (log path in TEST_RESULTS.md).
7. Update the matrix (status + evidence) and the state file.

A PARTIAL feature activates only the tests for behavior actually supported.
Never activate a test because a feature name appears in source code.
The script enforces the rule: it refuses to flip a feature to IMPLEMENTED
unless a passing test log is named, and it lists every feature whose matrix
status and state file disagree.

## 9. Repository layout (audited, not imposed)

Existing layout is kept. New files go into the existing structure:

```
tests/
├── fixtures/            # existing local fixtures (extended, not replaced)
├── smoke/
│   ├── probe-to-table.py    # NEW: probe JSON → spec table
│   └── gate-capability.py   # NEW: §8 gating mechanism
├── test262/  wpt/       # existing conformance corpora
docs/
├── TEST_CAPABILITY_MATRIX.md   # NEW (this task)
├── TESTING_STRATEGY.md         # NEW (this task)
├── TEST_RESULTS.md              # NEW (this task)
└── TEST_CAPABILITY_STATE.json  # NEW: §8 state file
crates/veyra-bidi/tests/client/testcap-*.mjs       # NEW: §6 gates
crates/veyra-devtools/tests/client/                # (existing probe scripts reused)
```

No folder or category is created as an active test unless its capability is
verified. Deferred categories stay as matrix rows, not as tests.

## 10. Commands (exact)

All from `~/workspace/veyra`, with `export PATH="$HOME/.cargo/bin:$PATH"` in
the same command. Log dir: `~/workspace/testcap-logs-v/`.

```sh
# Layer 0 — build (first, always)
cargo build --offline
cargo build --offline --release

# Layer 1 — battery
~/workspace/testcap-logs-v/run-battery.sh

# Layer 2 — regressions
~/workspace/testcap-logs-v/run-regressions.sh

# Layer 3 — raw BiDi
~/workspace/testcap-logs-v/run-raw.sh

# Layer 4 — Gate 3
~/workspace/testcap-logs-v/run-gate3.sh

# Layer 5 — smoke (both drivers; table via converter)
(cd crates/veyra-devtools/tests/client && node playwright-modern-probe.mjs) > ~/workspace/testcap-logs-v/smoke-cdp.log 2>&1
(cd crates/veyra-bidi/tests/client && node puppeteer-modern-probe-bidi.mjs) > ~/workspace/testcap-logs-v/smoke-bidi.log 2>&1
python3 tests/smoke/probe-to-table.py ~/workspace/testcap-logs-v/smoke-cdp.log ~/workspace/testcap-logs-v/smoke-bidi.log

# Layer 6 — Wikipedia probe
(cd crates/veyra-devtools/tests/client && node playwright-wikipedia.mjs) > ~/workspace/testcap-logs-v/wikipedia-probe.log 2>&1

# Layer 7 — M111 capability gates
(cd crates/veyra-bidi/tests/client && node testcap-sandbox-observer-bidi.mjs) > ~/workspace/testcap-logs-v/testcap-sandbox-observer.log 2>&1
(cd crates/veyra-bidi/tests/client && node testcap-sandbox-deferred-handlers-bidi.mjs) > ~/workspace/testcap-logs-v/testcap-sandbox-deferred-handlers.log 2>&1
(cd crates/veyra-bidi/tests/client && node testcap-select-onchange-bidi.mjs) > ~/workspace/testcap-select-onchange.log 2>&1
(cd crates/veyra-bidi/tests/client && node puppeteer-sandbox-realms-bidi.mjs) > ~/workspace/testcap-logs-v/testcap-sandbox-realms.log 2>&1
(cd crates/veyra-devtools/tests/client && node playwright-sandbox-realms.mjs) > ~/workspace/testcap-logs-v/testcap-sandbox-realms-cdp.log 2>&1

# Layer 8 — benchmarks
(cd crates/veyra-devtools/tests/client && node goto-timing.mjs ../../../../target/release/veyra) > ~/workspace/testcap-logs-v/bench-goto-release.log 2>&1
(cd crates/veyra-devtools/tests/client && node goto-timing.mjs ../../../../target/debug/veyra) > ~/workspace/testcap-logs-v/bench-goto-debug.log 2>&1
~/workspace/veyra/target/release/veyra bench > ~/workspace/testcap-logs-v/bench-cli.log 2>&1

# Gating check
python3 tests/smoke/gate-capability.py --check
```

## 11. What is NOT tested (deliberate, by design)

- Anything with matrix status NOT_IMPLEMENTED / DEFERRED / BLOCKED.
- Full web-platform conformance (WPT as a whole, Test262 as a whole) — only
  the subsets already used by milestones (tree-construction, Test262
  module-code) are referenced.
- Visual/pixel correctness beyond "a screenshot was produced" — a
  screenshot PASS means bytes were produced, never that rendering is correct.
- Live sites beyond the 11 in §4 (and the Wikipedia probe in §5) — and never
  Shopee / Tokopedia / TikTok / banks.
- Chromium comparisons as pass criteria (optional reference only).
