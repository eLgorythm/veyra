# TEST CAPABILITY PLAN — Capability-Aware Browser Engine Testing

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: M111 DONE & verified (2026-11-21) — El's hold ("tunggu M111 selesai dulu")
is released. Testing runs in the testing side chat; milestones stay in the Veyra side chat.

## §0. Binding rules (El's spec, 2026-11-21 10:40 — do not reinterpret)

1. Audit first: every capability claim comes from reading source code, never from docs
   or the roadmap alone.
2. Test only what exists and is testable from the actual implementation.
3. A not-implemented feature is NOT a test failure.
4. NO mock implementations to make a test look green.
5. Do NOT claim a feature is supported just because its API or data structure exists.
6. Distinguish IMPLEMENTED / PARTIAL / NOT_IMPLEMENTED / not-verifiable.
7. Do NOT change engine implementation to make a test pass.
8. Do NOT change or delete existing regression tests without a clear technical reason.
9. Do NOT treat the roadmap as evidence a feature exists.
10. All results must be reproducible.
11. Statuses: IMPLEMENTED | PARTIAL | NOT_IMPLEMENTED | BLOCKED | DEFERRED | VERIFIED.
    VERIFIED only from relevant tests that passed — NEVER from source existing.
12. Test classification: PASS | FAIL | SKIP | DEFERRED | BLOCKED. DEFERRED is neither
    PASS nor FAIL; it must not fail CI; its count is still reported.
13. A regression on a previously PASS feature must be detected.
14. Do not claim the work is done if only documentation was produced without running tests.

Full rules text (verbatim summary): `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/test-capability-audit-2026-11-21.md`
(§ "Aturan mengikat"). Memory pointer: `~/MEMORY.md` (Veyra testing workstream entry).

## §1. Audit facts (parent-verified 2026-11-21 10:40, read-only)

- Repo `~/workspace/veyra`, **NO `.git`** (only `.gitignore`) — no commit history;
  evidence = files + symbols + logs.
- Workspace: 15 crates, edition 2021, version 0.1.0, MIT, `[profile.release] opt-level = 2`.
  Crates: veyra-dom, veyra-css, veyra-style, veyra-html, veyra-layout, veyra-paint,
  veyra-compositor, veyra-core, veyra-engine-api, veyra-cli, veyra-net, veyra-js,
  veyra-resource, veyra-devtools, veyra-bidi.
- `#[test]` counts per crate (grep, NOT `cargo test` results): veyra-bidi 26,
  veyra-cli 0, veyra-compositor 24, veyra-core 15, veyra-css 41, veyra-devtools 6,
  veyra-dom 24, veyra-engine-api 363, veyra-html 22, veyra-js 463, veyra-layout 140,
  veyra-net 48, veyra-paint 56, veyra-resource 73, veyra-style 67.
- Drivers (do NOT change their config or mechanism without a technical reason):
  CDP `playwright-core 1.65.0` (`crates/veyra-devtools/tests/client/package.json`);
  BiDi `puppeteer-core 25.18.1` (`crates/veyra-bidi/tests/client/package.json`).
- 11-site probe scripts already exist — REUSE, do not rewrite from scratch:
  `crates/veyra-devtools/tests/client/playwright-modern-probe.mjs` (CDP) and
  `crates/veyra-bidi/tests/client/puppeteer-modern-probe-bidi.mjs` (BiDi).
- `tests/`: fixtures (`basic.html`, `form.html`, `js-smoke.html`, `malformed.html`,
  `table.html`), `test262`, `wpt` (`html5lib-tests`, `tree-construction`).
- Driver scripts (battery, regressions, raw, Gate 3) live in per-milestone log dirs,
  NOT in the repo. Freshest set: `~/workspace/m111-logs-v/` (`run-battery.sh`,
  `run-regressions.sh`, `run-raw.sh`, `run-gate3.sh`).
- Existing docs to consult (not to trust blindly): `BENCHMARKS.md`, `COMPATIBILITY.md`,
  `M43_PROBE_PLAN.md`, `MODERN_WEB_PROBE.md`, `MODERN_WEB_PROBE_EVALUATION.md`,
  `PROBE_REAL_SITES_DRAFT.md`, `REAL_SITE_PROBE.md`, plans M100–M111, `*_EVALUATION.md`.
- Machine state at plan time: free (no cargo/rustc running); disk 69G used / 81G free;
  binaries `target/debug/veyra` + `target/release/veyra` present (M111 build).
  Target-dir bloat rule (AGENTS.md): keep 2 newest test binaries per target; never
  `cargo clean` mid-chain; trust `df`, not `du`, on this btrfs volume.

## §2. M111 facts (parent-verified, from `docs/SANDBOX_RUNTIMES_EVALUATION.md` §7)

M111 = runtime-per-sandbox: each sandbox has its own Boa global
(`BoaRuntime::new_sandbox`) over one shared document (`SharedDocState`).
- Globals isolated both directions between realms; DOM shared (title mutation from a
  sandbox is visible in main; same node, same `sharedId`); cross-realm handle use
  fails honestly with `no such handle`.
- Tier 2: `script.addPreloadScript` with `sandbox` is accepted and runs in its realm
  on navigation.
- Cross-realm: `MutationObserver` now works cross-realm (shared mutation log);
  `awaitPromise` in a sandbox ticks all runtimes; inline `on*` handlers dispatched
  from a sandbox run in main but DEFERRED (end of the BiDi command, not synchronously
  inside the same evaluation); `addEventListener` registered in main does NOT fire
  when dispatch happens from a sandbox.
- Accepted, recorded deviations: CDP cross-driver gate (BiDi sandbox → CDP read)
  cannot be tested because CDP and BiDi servers are separate processes; a 50 ms
  timer can resolve in 2–7 ms (clock staleness, named follow-up).
- Parent numbers (do NOT re-derive; re-verify by re-running): Gate 1 BiDi 7/7 +
  CDP 5/5, engine `sandbox_realms` 8/8, battery 1526/1546/1526/52, TND 73/47,
  fuzz 2000/2000, cross-check 4723/47, regressions 125/125, raw 11/11, Gate 3 23/23,
  modern probe 11/11 both drivers + old Wikipedia probe PASS. Suite 131 → 139.

## §3. Deliverables (in order)

### 3.1 `docs/TEST_CAPABILITY_MATRIX.md`
Per-feature table, one row per feature, from SOURCE READS (cite file + symbol):
name | component/crate | implementation evidence (file + symbol) | limits |
runnable test | status | reason if deferred. Cover at minimum: HTML tokenization,
tree construction, document/element creation, node traversal, DOM serialization,
namespaces, event propagation; CSS tokenizer/parser, selector parsing/matching,
cascade, inheritance, custom properties, `var()` resolution, inline style, stylesheet
collection; JS runtime (Boa 0.22.0): parsing, execution, DOM integration, events,
Promise, async/await, modules; resource loading (URL parsing, navigation, requests,
responses, document/stylesheet/script loading); Browser APIs (URL, URLSearchParams,
History, fetch, XHR, localStorage, sessionStorage, WebSocket, MutationObserver);
automation (session create/manage, navigation, document retrieval, screenshot,
script evaluation, event subscription); BiDi commands/events actually supported
(39 methods: 38 spec-shaped + 1 Veyra `createRealm` extension — say so explicitly);
screenshot pipeline. No row gets VERIFIED in this document unless §3.5 ran its test
and it passed — matrix status before the run is IMPLEMENTED/PARTIAL at most.

### 3.2 `docs/TESTING_STRATEGY.md`
Categories A–F from El's spec (HTML & DOM, CSS, JavaScript, Resource Loading,
Browser APIs, Automation & BiDi) with per-category scope rules (e.g. no layout/paint/
visual assertions where that implementation is absent); classification + CI policy
(required vs deferred; deferred never fails CI; PASS regressions must be caught);
capability-gating mechanism (§3.6); exact commands to run each test group.

### 3.3 Smoke test — 11 websites × 2 drivers (PRIORITY 1)
Sites (exact, do not change): example.com, Wikipedia, Hacker News, TodoMVC,
react.dev, vuejs.org, angular.dev, svelte.dev, nextjs.org, developer.mozilla.org,
web.dev. Per site × driver: goto, load, title readable, body present and non-empty,
screenshot taken. REUSE the two existing probe scripts; add only a thin runner if
needed to emit the required table. Record every combination separately in
`docs/TEST_RESULTS.md` as: Website | Driver | Goto | Load | Title | Body |
Screenshot | Result (PASS/FAIL/BLOCKED). External failures (network/DNS/site-side)
are distinguished from engine failures; timeouts are recorded with their value;
a successful screenshot is NOT a claim of correct rendering; record the error and
all diagnostics available. **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

### 3.4 Wikipedia heavy page probe — SEPARATE from smoke (PRIORITY 2)
Reuse the existing Wikipedia probe. Report separately: document size (baseline
~109,000 text chars / ~146,000 incl. markup — do NOT change the baseline without
documenting it), DOM construction, large-text processing, memory (RSS/peak),
processing time. Never merge its numbers into the smoke table.

### 3.5 M111-specific tests (PRIORITY 3)
New gate scripts (both drivers where the capability exists; BiDi-first where the
feature is BiDi-only) under the existing client test dirs, following existing naming:
1. Sandbox global isolation both directions (marker set in sandbox invisible in main
   and vice versa; `createRealm` + `realmCreated` with `sandbox` per navigation).
2. Shared DOM (title mutation from sandbox visible in main; same node `sharedId`).
3. Cross-realm handle use fails honestly (`no such handle`).
4. `script.addPreloadScript` with `sandbox` runs in its realm on navigation.
5. `MutationObserver` cross-realm (shared mutation log).
6. `awaitPromise` in a sandbox ticks all runtimes.
7. Inline `on*` dispatched from a sandbox runs in main but DEFERRED (end of command).
8. `addEventListener` in main does NOT fire on sandbox dispatch.
9. Puppeteer flows fixed in M111 (regression-prove they stay fixed): `page.select` +
   inline `onchange`; `waitForSelector` (mutation + interval polling); second
   navigation.
Do NOT attempt the CDP cross-driver gate (recorded M111 deviation: separate
processes) — record it as BLOCKED with that reason, not as a failure.

### 3.6 Fixtures lokal
Under `tests/fixtures/` (extend, do not replace existing): deterministic, no
internet, explicit expected results, grouped by verified capability. No fixtures
for not-implemented features.

### 3.7 Benchmarks (only for operations that exist)
Navigation latency, HTML parse time, DOM construction/traversal time, CSS parse
time, style computation time, screenshot latency, peak memory, idle memory (only
if validly measurable). Record: hardware, OS, kernel, build profile, compiler
version, test config, input size, repetitions, mean + median, peak memory.
No invented numbers; no cross-configuration comparisons. Chromium comparison is
optional, never a pass criterion. Reuse `crates/veyra-cli/src/bench.rs` /
`goto-timing.mjs` where they fit; note the M93 harness lesson (reconcile ≥90%).

### 3.8 Automatic capability gating
Implement the mechanism (script + doc): a feature flips NOT_IMPLEMENTED →
IMPLEMENTED only after audit → relevant tests determined → prerequisites verified
→ tests activated → tests run → results recorded → matrix updated. A PARTIAL
feature activates only tests for behavior actually supported. Never activate a
test because a feature name appears in source.

### 3.9 `docs/TEST_RESULTS.md`
Every run in this task, with evidence: exact commands, log file paths (under the
new log dir), counts (PASS/FAIL/SKIP/DEFERRED/BLOCKED tallies), per-site table (§3.3),
Wikipedia numbers (§3.4), M111 gate results (§3.5), benchmark tables (§3.7),
regressions found, and issues needing investigation. Leave a clearly-marked
"§7 — Parent verification" section EMPTY for the parent.

## §4. Execution rules

- Log dir: `~/workspace/testcap-logs-v/` (NEW). Copy ALL FOUR drivers from
  `~/workspace/m111-logs-v/` (battery, regressions, raw, gate3) and update `L=` in
  EVERY one to the new dir BEFORE the first run, then diff all four against the
  M111 originals (M80 lesson: a missed `L=` overwrites the previous milestone's
  per-script logs).
- Build FIRST: `export PATH="$HOME/.cargo/bin:$PATH" && cd ~/workspace/veyra &&
  cargo build --offline` (debug + release, the BINARY — gate scripts do not rebuild).
  Run suites SEQUENTIALLY; never start a second cargo run beside a live one.
  Every `muse.exec` is a fresh shell: prefix the PATH export + `cd` in the SAME
  command as every cargo invocation.
- Battery runs use `--no-fail-fast`. Keep verification logs OUT of /tmp.
- No engine changes. No mocks. No edits to existing regression scripts except
  copying them to the new log dir. New test scripts only.
- If a run goes red, report it red with the log evidence; do not soften it, do not
  re-run silently to get a green number — one documented re-run with cause is allowed.
- Brevity guard: all long output goes to log files; the report-back to the parent is
  ONE concise message (what shipped, files, measured numbers only, no pasted logs).

## §5. Report-back (one message)

Shipped files (with line counts), the three docs, smoke table summary (x/22),
Wikipedia numbers, M111 gate tallies, benchmark summary, DEFERRED count, any FAIL
or BLOCKED item with its log path. No log paste. No claim beyond what ran.
