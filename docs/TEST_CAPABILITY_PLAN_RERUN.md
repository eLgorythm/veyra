# TEST CAPABILITY PLAN — RE-RUN 2 (after the M113–M122 chain)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: the M111/M112 remainder chain is DONE (M122 verified 2026-11-22 ~18:35).
El's order (2026-11-22 02:35–02:36): run the three testings after the chain —
this plan is testing #1 of 3 (capability-aware re-run). Testings #2 (automation
compat audit) and #3 (JS standard compat) run AFTER this one, each with its
own plan — do NOT start them here.

## §0. Binding rules (unchanged from run 1)

El's spec (2026-11-21 10:40) still binds: audit first from source; test only
what exists; not-implemented is NOT a failure; NO mocks; NO claiming support
from API/structure alone; NO engine changes to pass tests; NO changing or
deleting existing regression tests without a clear technical reason; all
results reproducible; VERIFIED only from relevant tests that passed — NEVER
from source existing; DEFERRED is neither PASS nor FAIL and never fails CI.
Full rules: `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/test-capability-audit-2026-11-21.md`
(§ "Aturan mengikat"). Run 1 plan: `docs/TEST_CAPABILITY_PLAN.md`.

## §1. Run 1 baseline (2026-11-21, parent-verified)

- Matrix: 144 features, **16 VERIFIED** (15 in run 1 + the M112 (7b) flip).
  `gate-capability.py check` OK (144 agree). State: `docs/TEST_CAPABILITY_STATE.json`.
- Smoke 22/22 PASS; Wikipedia 8,326 ms / 146,731 chars textContent
  (baseline NOT changed: ~109k = innerText, ~146k = textContent).
- Battery 1526/1546/1526/52, TND 73/47, fuzz 2000/2000 0 panics;
  regressions 125/125, raw 11/11, Gate 3 23/23.
- One FAIL found then CLOSED by M112: (7b) inline `on*` from sandbox.
  `TEST_RESULTS.md` §§1–9 is run 1's record — DO NOT rewrite it; append §10.
- Run 1 log dir: `~/workspace/testcap-logs-v/` (193 files).
  Parent verify logs: `~/workspace/testcap-verify-v/`.

## §2. What changed since run 1 — the M113–M122 delta (audit these)

M113 window dispatch from sandbox (`window.dispatchEvent` reaches main
listeners via the drain; suite 142 → 146; battery 1533/1551/1533/52;
regressions 129/129). M114 timer staleness (50 ms timer resolves ~50 ms;
JS clock refreshed at engine command start; battery 1535/1555/1535/52).
M115 `run_scripts` order (preload runs in REGISTRATION order across realms,
per WD §7.6.2 — the plan's pin-current-order was OVERTURNED by the spec
audit; suite 148 → 153). M116 first-use tax — MEASURED NO-WIN, zero engine
change (keep lazy; 2 new tests + BiDi gate 5/5 as a tripwire). M117
session-scoped preload (cross-session preload order still global — named
follow-up). M118 module identity. M119 onload unification (`window.onload`
+ body `onload` now ONE window slot, last writer wins, `this` = Window;
generalizes to 24 window-reflecting names). M120 worker realms
(`new Worker()` end-to-end both drivers; `realmCreated` with
`owners: [<window realm>]`; `postMessage` JSON-only; `fetch`/
`importScripts`/nested worker out of Tier 1). M121 sync delivery (merged
walk, sandbox-first per node/phase; `stopPropagation`/`preventDefault`
flow back; drain M111–M113 DELETED). M122 combined CDP+BiDi server
(`veyra both`: one process, one `EngineActor`, two loopback listeners,
one blank tab; cross-protocol visibility + evaluate + events; close from
either side kills the process; battery 1564/1584/1564/52, regressions
138/138, raw 14/14, Gate 3 23/23, probe 11/11 both drivers).

Eval docs (read the §7 parent numbers, not the builder's claims):
`docs/COMBINED_SERVER_EVALUATION.md`, `docs/SYNC_DELIVERY_EVALUATION.md`,
`docs/WORKER_REALMS_EVALUATION.md`, `docs/ONLOAD_UNIFICATION_EVALUATION.md`,
`docs/MODULE_IDENTITY_EVALUATION.md`, `docs/SESSION_PRELOAD_EVALUATION.md`,
plus the M113–M115 evals (find them under `docs/*EVALUATION.md`).
Freshest driver set: `~/workspace/m122-logs-v/`.

**M122 baseline (parent-verified, the numbers to beat or match):**
battery 1564/1584/1564/52, TND 73/47, fuzz 2000/2000, cross-check 4837/47,
regressions 138/138, raw 14/14, Gate 3 23/23, probe 11/11 both drivers
+ old Wikipedia probe PASS.

## §3. Deliverables (in order)

### 3.1 Re-audit the matrix — `docs/TEST_CAPABILITY_MATRIX.md`
Read every row touched by the §2 delta from SOURCE (cite file + symbol):
window dispatch, timer behavior, preload/run_scripts order, session-scoped
preload, module identity, onload unification, worker realms, sync delivery,
combined server. Add rows for genuinely new capabilities (worker realms,
`veyra both`, sync delivery semantics); mark M116's no-op explicitly
(no capability change — do NOT invent a row). Re-verify the 16
already-VERIFIED rows by RUNNING their tests: a previously-VERIFIED row
that now FAILS is a REGRESSION FINDING — report it in §10 with its log,
do NOT silently change its status (status changes on regressions are the
parent's call).

### 3.2 Flips — via `tests/smoke/gate-capability.py flip` ONLY
Flip a row to VERIFIED only with a passing test log as evidence
(`--log` + `--evidence` must match the log verbatim — see run 1 §9 for
the exact invocation). Then update that row's Status column by hand.
Run `check` after every batch — it must print OK (144+ features agree).
Do NOT flip from source reads, and do NOT flip the broad
"GlobalEventHandlers" row (only the sandbox-deferred sub-behaviour is
gated, per run 1 §9).

### 3.3 Re-run everything — new log dir `~/workspace/testcap2-logs-v/`
Battery (`--no-fail-fast`), regressions, raw, Gate 3, smoke 11×2 (reuse
the existing probe scripts), Wikipedia probe (separate; baseline NOT
changed), M111/M112 gates (testcap-*.mjs — now permanent regressions),
benchmarks (goto-timing debug + release, `veyra bench`). Re-run the
M113–M122 gates that ride the regression glob where they exist as
separate scripts. If a run goes red, report it red with the log
evidence; one documented re-run with cause is allowed — never silently
re-run to green.

### 3.4 `docs/TEST_RESULTS.md` — append §10 (do NOT touch §§1–9)
§10 records: environment (same §1 format), suite tallies vs the §2
M122 baseline, smoke table (22 rows), Wikipedia numbers, M113–M122
gate results, benchmark tables, DEFERRED count, regressions found,
and a "§10.7 — Parent verification" section left EMPTY for the parent.

### 3.5 `docs/TESTING_STRATEGY.md` — update ONLY where reality changed
New gates, the combined server (`veyra both`), worker realms, and the
M122 known limitation below. Everything else stays.

### 3.6 Gating state
`docs/TEST_CAPABILITY_STATE.json` via the flip tool only (plus the
hand-rename rule from run 1 §9 if a row must be reworded: rename
consistently in matrix + state, then `check` must pass).

## §4. Known findings to watch (report, do NOT fix, do NOT dodge)

- **M122 Playwright `page.evaluate` HANG on late-attached tabs** (eval
  `COMBINED_SERVER_EVALUATION.md` §2): Playwright evaluate hangs on a
  tab whose navigation/frame Playwright never saw (pre-existing blank
  tab, or a tab navigated via BiDi) — proven by the parent with a 20 s
  watchdog against plain `veyra devtools` and `veyra both`; the same tab
  navigated by Playwright itself works. Real CDP gap (frame +
  execution-context events for late-attached tabs), NOT a test artifact.
  If the smoke/probe runs hit it, record it as a finding with the eval
  reference — do NOT silently avoid those tabs, and do NOT work around
  it by navigating everything through Playwright first. For BiDi→CDP
  reads use raw CDP `Runtime.evaluate` (which works) and note the
  difference. (Testing #2 will dig into this properly; here it is a
  watch item only.)
- **M116 NO-WIN**: no engine change — there is no new capability to flip.
- **M121's mid-milestone 134/137**: the 3 failures were the milestone's
  own findings, fixed in M121 — the re-run must show 138/138; anything
  less is a regression finding, not a re-run artifact.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §5. Execution rules

- Log dir: `~/workspace/testcap2-logs-v/` (NEW). Copy ALL FOUR drivers
  from `~/workspace/m122-logs-v/` (battery, regressions, raw, gate3) and
  update `L=` in EVERY one to the new dir BEFORE the first run, then diff
  all four against the M122 originals (M80 lesson).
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

Shipped files (with sizes), matrix flips (old → new VERIFIED count),
smoke table summary (x/22), Wikipedia numbers, battery/regressions/raw/
Gate 3 tallies vs the §2 baseline, benchmark summary, DEFERRED count,
any FAIL/BLOCKED/regression finding with its log path. No log paste.
No claim beyond what ran.
