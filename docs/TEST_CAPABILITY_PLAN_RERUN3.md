# TEST CAPABILITY PLAN — RE-RUN 3 (after the M123–M146 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by El (2026-11-28 19:10 WIB) after M146 DONE &
parent-verified. This is testing #1 of 3 in the re-run (same scope as
the 2026-11-22 run, re-baselined to the current state). Testings #2
(automation compat audit) and #3 (JS standard compat) run AFTER this
one, each with its own plan — do NOT start them here.

## §0. Binding rules (unchanged since run 1)

El's spec (2026-11-21 10:40) still binds: audit first from source; test
only what exists; not-implemented is NOT a failure; NO mocks; NO claiming
support from API/structure alone; NO engine changes to pass tests; NO
changing or deleting existing regression tests without a clear technical
reason; all results reproducible; VERIFIED only from relevant tests that
passed — NEVER from source existing; DEFERRED is neither PASS nor FAIL
and never fails CI. Full rules:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/test-capability-audit-2026-11-21.md`
(§ "Aturan mengikat"). Run 1 plan: `docs/TEST_CAPABILITY_PLAN.md`.
Run 2 plan: `docs/TEST_CAPABILITY_PLAN_RERUN.md`.

## §1. Run 2 baseline (2026-11-22, parent-verified)

- Matrix: 152 features, **25 VERIFIED**. `gate-capability.py check`
  printed OK then. `TEST_RESULTS.md` §§1–10 is the record — DO NOT
  rewrite it; append §11. Run 2 log dir: `~/workspace/testcap2-logs-v/`.
- Suites at run 2: battery 1564/1584/1564/52, TND 73/47, fuzz 2000/2000,
  regressions 138/138, raw 14/14, Gate 3 23/23, smoke 22/22, probe 11/11.
- **The Nov 22 findings this arc was built to close** (testing #2 audit
  + testing #3 JS compat, all forwarded to the Veyra parent and all
  addressed by M123–M131 — see §2): stale keep-alive pool reuse
  (audit F2), `page.content()` failing both paths (audit F3),
  Playwright `page.evaluate` hang on pre-existing tabs (audit F1,
  refined: missed frame events), `window.onerror` never called (JS F1),
  click does not move focus (JS F2), `URL.href` drops the fragment
  (JS F3), `location.href` has no setter (JS F4), awaitPromise
  evaluate right after `goto` throws "Execution context was destroyed"
  (JS G2). The re-run's job is to CHECK whether each is actually
  closed by a passing test — never to assume it from the milestone
  having shipped.
- Wikipedia probe: separate from smoke; baseline NOT changed
  (~109k = `innerText`, ~146k = `textContent`).

## §2. What changed since run 2 — the M123–M146 delta (audit these)

M123 keep-alive (stale-pool fix — audit F2's root cause). M124
`URL.href` (fragment — JS F3). M125 `location.href` setter (JS F4).
M126 click-to-focus (JS F2). M127 G2 race (JS G2). M128 `window.onerror`
(JS F1). M129 `page.content` (audit F3). M130 evaluate hang (audit F1).
M131 `exceptionDetails` line/column (was (0,0), now real — the BiDi
no-message asymmetry from testing #2 is NOT closed by this; only the
position). M132 `classList`. M133 `firstElementChild`. M134
`navigator.userAgent`/`platform`. M135 `import.meta.resolve`. M136
import maps. M137 cross-origin modules. M138 CORS Tier 1 for `fetch()`.
M139 six-item CORS Tier 1 follow-up bundle. M140 credentials channel
(per-hop cookie rules, preflight always `omit`, XHR `withCredentials`).
M141 worker-listing flake (starvation-by-silence proven; BiDi events
forwarded only as a side effect of command processing). M142 CORS Tier 2
for the module loader. M143 gate 16 (worker importing a cross-origin
module without ACAO refused end to end). M144 six-item CORS Tier 2
follow-up bundle. M145 header hygiene (Fetch §4.5 steps 12+13: strip
non-safelist headers on cross-origin redirect hops + 303→GET).
M146 CDP auth stage (`Fetch.authRequired` + `Fetch.continueWithAuth`,
CDP server ONLY, zero engine/BiDi — a CDP-surface capability, not an
engine one; do NOT flip engine rows for it).

Eval docs (read the §7 parent numbers, not the builder's claims):
`docs/CDP_AUTH_STAGE_EVALUATION.md` (M146),
`docs/WINDOW_ONERROR_EVALUATION.md` (M128),
`docs/WORKER_REALM_FLAKE_EVALUATION.md` (M141),
`docs/WORKER_MODULE_DENY_GATE_EVALUATION.md` (M143), plus the
M123–M127, M129–M140, M142, M144, M145 evals (find them under
`docs/*EVALUATION.md`).
Freshest driver set: `~/workspace/m146-logs-v/`.

**M146 baseline (parent-verified, the numbers to beat or match):**
battery default **1707/0**, realtext **1727/0**, nodefault **1707/0**,
stub **66/0**, TND **73/47**, fuzz **2000/2000** 0 panics, M11 ✓✓,
cross-check **5280/47**; regressions **174/174** (parent re-run
as-run; the builder's 173/174 was a proven Wikipedia flake);
raw **16/16**; Gate 3 **23/23**; probe **11/11** both drivers +
old 3/3; jscompat **78/0/0** both drivers; CDP methods **81 → 82**
(new `Fetch.continueWithAuth`).

## §3. Deliverables (in order)

### 3.0 FIRST — reconcile the matrix/state drift (4 problems, found 2026-11-29)
`gate-capability.py check` currently FAILS with 4 problems — the
milestone arc updated one side but not the other. Before any flip,
audit EACH from source + its test and reconcile to the TRUE status:
- CORS — matrix PARTIAL, state NOT_IMPLEMENTED.
- Import maps — matrix IMPLEMENTED, state NOT_IMPLEMENTED.
- `import.meta.url` — matrix IMPLEMENTED, state PARTIAL.
- MISSING in state file: `navigator.userAgentData` (matrix IMPLEMENTED).
Do NOT just pick the matrix side or the state side — the correct
status is whatever the tests prove. Record the reconciliation (what
was wrong, what the test shows, what it is now) in §11. After the
fix, `check` must print OK before any flip is attempted.

### 3.1 Re-audit the matrix — `docs/TEST_CAPABILITY_MATRIX.md`
Read every row touched by the §2 delta from SOURCE (cite file +
symbol): keep-alive, URL.href, location.href setter, click-to-focus,
G2 race, window.onerror, page.content, evaluate hang, exceptionDetails
position, classList, firstElementChild, navigator.userAgent/platform,
import.meta.resolve, import maps, cross-origin modules, CORS Tier 1 +
Tier 2 + credentials channel, header hygiene, CDP auth. Add rows for
genuinely new capabilities (CORS fetch, credentials channel, CDP auth
— marked as CDP-surface, not engine); mark M146 explicitly as
CDP-only. Re-verify the 25 already-VERIFIED rows by RUNNING their
tests: a previously-VERIFIED row that now FAILS is a REGRESSION
FINDING — report it in §11 with its log, do NOT silently change its
status (status changes on regressions are the parent's call).

### 3.2 Flips — via `tests/smoke/gate-capability.py flip` ONLY
Flip a row to VERIFIED only with a passing test log as evidence
(`--log` + `--evidence` must match the log verbatim — see run 1 §9
for the exact invocation). Then update that row's Status column by
hand. Run `check` after every batch — it must print OK (152+
features agree). Do NOT flip from source reads, and do NOT flip the
broad "GlobalEventHandlers" row (only the gated sub-behaviour counts,
per run 1 §9). Do NOT flip engine rows for M146 (CDP-only).

### 3.3 Re-run everything — new log dir `~/workspace/testcap3-logs-v/`
Battery (`--no-fail-fast`), regressions, raw, Gate 3, smoke 11×2 (reuse
the existing probe scripts), Wikipedia probe (separate; baseline NOT
changed), M113–M122 + M123–M146 gates that ride the regression glob,
benchmarks (goto-timing debug + release, `veyra bench`). If a run goes
red, report it red with the log evidence; one documented re-run with
cause is allowed — never silently re-run to green. The Wikipedia
probe's 10 s gate failed on live-network slowness in run 2 (§10.4);
if it fails again, do the parent's 30 s confirmation run and classify
it the same way — do NOT re-baseline the probe.

### 3.4 `docs/TEST_RESULTS.md` — append §11 (do NOT touch §§1–10)
§11 records: environment (same §1 format), the §3.0 reconciliation,
suite tallies vs the §2 M146 baseline, smoke table (22 rows),
Wikipedia numbers, M123–M146 gate results, benchmark tables,
DEFERRED count, regressions found, and a "§11.9 — Parent
verification" section left EMPTY for the parent.

### 3.5 `docs/TESTING_STRATEGY.md` — update ONLY where reality changed
New gates, CORS tiers, the credentials channel, CDP auth (CDP-only),
the M146 open watch items (§4). Everything else stays.

### 3.6 Gating state
`docs/TEST_CAPABILITY_STATE.json` via the flip tool only (plus the
hand-rename rule from run 1 §9 if a row must be reworded: rename
consistently in matrix + state, then `check` must pass).

## §4. Known findings / watch items (report, do NOT fix, do NOT dodge)

- **M146 open watch items** (from the eval): the M123 retry guard
  and the interception-override end-to-end gate remain open; the
  auth refcount must be mirrored at every future refcount-drop site
  (seven sites listed in the eval §1). These are parent-side items —
  record whether the re-run touches them, do not fix them here.
- **M146 verification stall (2026-11-28/29):** the parent's
  verification stalled ~8 h when a background reminder died with a
  VM restart. Do NOT trust a background reminder to survive a
  restart: check the run logs directly on a timer during long
  verification and report position without waiting for a handoff.
- **BiDi no-message asymmetry (testing #2 §5) is NOT closed by
  M131** — M131 fixed line/column only. Do NOT flip any row that
  claims BiDi exception messages exist.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §5. Execution rules

- Log dir: `~/workspace/testcap3-logs-v/` (NEW). Copy ALL FOUR drivers
  from `~/workspace/m146-logs-v/` (battery, regressions, raw, gate3)
  and update `L=` in EVERY one to the new dir BEFORE the first run,
  then diff all four against the M146 originals (M80 lesson).
- Build FIRST: `export PATH="$HOME/.cargo/bin:$PATH" && cd ~/workspace/veyra &&
  cargo build --offline` (debug + release, the BINARY — gate scripts do
  not rebuild). Run suites SEQUENTIALLY; never start a second cargo run
  beside a live one. Every `muse.exec` is a fresh shell: prefix the PATH
  export + `cd` in the SAME command as every cargo invocation.
- Battery runs use `--no-fail-fast`. Keep verification logs OUT of /tmp.
- No engine changes. No mocks. No edits to existing regression scripts
  except copying them to the new log dir. New test scripts only.
- Brevity guard: all long output goes to log files; the report-back to
  the parent is ONE concise message (what shipped, files, measured
  numbers only, no pasted logs).

## §6. Report-back (one message)

Shipped files (with sizes), the §3.0 reconciliation, matrix flips
(old → new VERIFIED count), smoke table summary (x/22), Wikipedia
numbers, battery/regressions/raw/Gate 3 tallies vs the §2 baseline,
benchmark summary, DEFERRED count, any FAIL/BLOCKED/regression
finding with its log path. No log paste. No claim beyond what ran.
