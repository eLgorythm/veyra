# JAVASCRIPT STANDARD COMPATIBILITY TESTS — PLAN

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: testing #3 of 3 (El's order 2026-11-22 02:35–02:36, chain M113–M122
DONE). Testing #1 (capability-aware re-run 2) DONE & parent-verified
2026-11-22 ~19:30 WIB (matrix 152 / 25 VERIFIED). Testing #2 (automation
compat audit) DONE & parent-verified 2026-11-22 ~20:00 WIB (YELLOW/YELLOW;
findings: evaluate hang on pre-existing tabs, stale keep-alive, and
`page.content()` failing both paths — see
`docs/AUTOMATION_COMPATIBILITY.md` §§3–5). This is the LAST testing.

## §0. The spec (El, 2026-11-22 02:33 WIB — binding)

`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/javascript-compat-spec-2026-11-22.md`.
Objective: verify STANDARD JavaScript execution in VEYRA'S browser runtime
(Boa 0.22.0) through BOTH automation paths (Puppeteer → BiDi, Playwright →
CDP). The warning in the spec binds hardest here: passing evaluate through
CDP/BiDi does NOT prove the engine works — verify execution actually happens
inside Veyra's runtime (side effects observable in the DOM/engine state,
cross-path reads of the same document via `veyra both`, never the automation
client's Node runtime as a substitute).

## §1. Baseline the tests stand on (do NOT re-run everything)

- Re-run 2 matrix: 152 features, 25 VERIFIED (`docs/TEST_CAPABILITY_MATRIX.md`,
  `docs/TEST_RESULTS.md` §10). Read the matrix rows for JS/DOM/events/async
  before scoping — it already records what is IMPLEMENTED vs
  NOT_IMPLEMENTED vs PARTIAL (e.g. `outerHTML` NOT bound, `XMLSerializer`
  absent — both proven in testing #2; do NOT build fixtures on them).
- Automation audit: BiDi 39 command arms, CDP 81 methods / 15 domains;
  smoke 22/22; both paths' evaluate works on tabs the driver saw navigate.
- Known gaps to scope around (from the matrix + the modern-web gap note):
  TextEncoder/Decoder missing, ResizeObserver missing, `URL.createObjectURL`
  / `blob:` missing, import maps / cross-origin modules / `import.meta.resolve`
  missing, shadow DOM / iframe / service worker / WASM absent. Anything in
  this class is DEFERRED, never FAIL — the spec §B/§F says so explicitly.

## §2. Audit first — from SOURCE, before any test runs

Read `crates/veyra-js/src/bindings.rs` (what the JS runtime actually binds),
`crates/veyra-engine-api/src/lib.rs` (engine-side DOM/HTML surface), and the
M113–M122 evals for the newest semantics: M114 timers resolve at ~real time
(50 ms ≈ 50 ms — async tests use real tolerances, never M111-era 2 ms
assumptions), M115 `run_scripts` runs in REGISTRATION order across realms,
M119 onload unification (one window slot), M121 sync delivery (handlers fire
synchronously inside the sandbox evaluate). Produce a scope table first:
feature → implemented (test) / not implemented (DEFERRED) / partial (test
the implemented part, note the limit). No test is written for a feature
whose implementation status is unknown — audit it first.

## §3. Deliverables

### 3.1 Fixtures — local, deterministic (`tests/smoke/` or a fixtures dir)
Spec §H list: `basic-script.html`, `variables-functions.html`,
`arrays-objects.html`, `dom-manipulation.html`, `event-handling.html`,
`async-execution.html`, `promise-microtask.html`, `browser-apis.html`,
`module-loading.html`. Fixtures needing an unavailable feature are
DEFERRED and NOT forced to run. Each fixture asserts through the DOM
(a marker element / title / attribute the test reads back), so the
result proves execution inside Veyra, not just a returned value.

### 3.2 Per-section runs — both drivers, separately
- **A. Script loading & execution:** inline `<script>`, external
  `<script src>`, execution order, global scope, `var`/`let`/`const`,
  function declarations, strict mode, script errors (error surfaces,
  does not silently pass).
- **B. ECMAScript features:** basic (numbers/strings/boolean/null/
  undefined/variables/operators/conditionals/loops/functions/arrow
  functions), data structures (arrays/objects/property access/
  destructuring/spread/template literals), modern (classes, modules
  `import`/`export`, Promises, async/await, Map/Set, Symbol, optional
  chaining, nullish coalescing). Unimplemented → DEFERRED, never FAIL.
- **C. DOM integration:** `document`, `body`, `title`,
  `getElementById`, `querySelector(All)`, `createElement`,
  `appendChild`, `removeChild`, `textContent`, `innerHTML`,
  `classList`, `setAttribute`/`getAttribute`. VERIFY THE DOM CHANGE
  (read the mutated DOM back through the OTHER path where possible
  via `veyra both`), not just that the script ran.
- **D. Events:** `addEventListener`/`removeEventListener`, click,
  input, keyboard, bubbling, propagation, `DOMContentLoaded`, `load`.
  Local fixtures with deterministic outcomes only.
- **E. Async:** `setTimeout`/`setInterval`, Promise resolution AND
  rejection, `async`/`await`, microtask execution, event-loop
  ordering. Do NOT count "a Promise object can be created" as a
  pass — verify the ORDER and the RESULTS.
- **F. Browser APIs:** audit first, test only what exists (`console`,
  `URL`, `URLSearchParams`, `fetch`, `XMLHttpRequest`, `localStorage`,
  `sessionStorage`, `history`, `location`, `navigator`, `WebSocket`,
  `MutationObserver`). Unavailable → DEFERRED.
- **G. Execution through automation, per path:** Puppeteer BiDi
  `page.evaluate()` (+ `evaluateHandle` if supported): return value,
  exception propagation, DOM inspection. Playwright CDP the same.
  Prove both clients execute in Veyra's runtime (cross-path DOM
  reads, Veyra-side side effects).

### 3.3 `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`
The spec's §I table (Feature × Implementation × Puppeteer BiDi ×
Playwright CDP × Status) for every row in the spec (Inline script,
External script, Variables, Functions, Arrow functions, Arrays,
Objects, Classes, DOM manipulation, Event handling, Promise,
Async/await, Event loop, Fetch, WebSocket, ES Modules — plus every
feature actually tested). No result filled from assumption — every
cell cites a log. Then §J verdicts, one per area (Basic JS
compatibility, ECMAScript coverage, JS execution, DOM integration,
Async execution, Browser API compatibility, Automation evaluation
compatibility): GREEN (all supported required tests pass), YELLOW
(partial / limitations), RED (a claimed-supported basic feature
fails), DEFERRED (not available to test).

## §4. Watch items (learned from testings #1–#2 — do not re-learn them)

- **M122 hang:** Playwright `page.evaluate` hangs on tabs Playwright
  never saw navigate. JS tests must navigate via Playwright itself
  (or connect before the navigation) and must record the tab origin
  per test; if a hang is hit, record it with the origin — do NOT
  silently re-navigate through Playwright and call it green.
- **Stale keep-alive (testing #2, Finding 2):** the first navigation
  to the same host after ~25 s idle fails deterministically with
  `SendRequest`. Fixture servers: navigate up front, keep idle gaps
  short, or restart the fixture server per section. If a navigation
  fails with `SendRequest` after an idle gap, retry ONCE, record
  both attempts, and classify it as the known finding — do not
  count the retry as a clean pass without the note.
- **Wikipedia/live-network slowness:** live goto took 12–14 s today
  (re-run 2 §10.4). Prefer local fixtures; any live-site use gets
  the measured ms recorded and external slowness classified as
  external.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §5. Execution rules

- Log dir: `~/workspace/jscompat-logs-v/` (NEW). New scripts and
  fixtures only; no edits to existing regression scripts. All long
  output to log files; the report-back is ONE concise message.
- Build FIRST: `export PATH="$HOME/.cargo/bin:$PATH" && cd ~/workspace/veyra &&
  cargo build --offline` (debug + release, the BINARY). Suites run
  SEQUENTIALLY; never start a second cargo run beside a live one.
  Every `muse.exec` is a fresh shell: prefix the PATH export + `cd`
  in the SAME command as every cargo invocation. Keep logs OUT of /tmp.
- No engine changes. No mocks. If a run goes red, report it red with
  the log evidence; one documented re-run with cause is allowed —
  never silently re-run to green. Watchdogs on any evaluate/goto
  that can hang (20 s, matching the audit's probes).

## §6. Report-back (one message)

Shipped files (with sizes), the §I table summary (counts per status),
the §J verdicts per area, every FAIL/PARTIAL finding with its log
path + source location + repro steps, and the DEFERRED list with
the reason each is deferred. No log paste. No claim beyond what ran.
