# TEST CAPABILITY PLAN — RE-RUN 4 (after the M147–M151 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by El (2026-11-29, after M151 DONE & verified).
This is testing #1 of 3 in the re-run (same scope as the 2026-11-22
and 2026-11-29 runs, re-baselined to the current state). Testings #2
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
Run 3 plan: `docs/TEST_CAPABILITY_PLAN_RERUN3.md`.

## §1. Run-3 baseline (2026-11-29, parent-verified)

- Matrix: 169 features, **VERIFIED 40**. `gate-capability.py check`
  prints OK (169 agree) at run-4 start — no drift to reconcile this
  time (run 3 needed a 4-item reconciliation; this run starts clean).
  `TEST_RESULTS.md` §§1–11 is the record — DO NOT rewrite it; append
  §12. Run-3 log dir: `~/workspace/testcap3-logs-v/`.
- Suites at run 3: battery 1707/1727/1707/66 effective, TND 73/47,
  fuzz 2000/2000, regressions 174/174 effective, raw 16/16, Gate 3
  23/23, smoke 22/22, probe 11/11. All three run-2 findings CLOSED
  (automation audit) and all five JS findings CLOSED (78/0/0 both
  paths) — the re-run 3 verdicts were GREEN / GREEN / GREEN.
- Wikipedia probe: separate from smoke; baseline NOT changed
  (~109k = `innerText`, ~146k = `textContent`).

## §2. What changed since run 3 — the M147–M151 delta (audit these)

M147 five small gaps bundle (from the 2026-11-29 daily research):
`@supports` CSS evaluation, windows-1252 decoding,
`Emulation.setTimezoneOverride`, `navigator.clipboard`,
`HTMLMediaElement` surface. Eval: `docs/M147_EVALUATION.md`.
M148 `Target.attachToBrowserTarget` (CDP-surface only — a CDP method,
CDP 83 → 84; do NOT flip engine rows for it). Eval:
`docs/TARGET_ATTACH_BROWSER_EVALUATION.md`. M149 Puppeteer pin bump
25.18.1 → 25.19.0 (client pin only, no engine change — the audit must
confirm the pin bump did not break any gate; the pin itself is not a
capability). M150 retire the raw-WS phases in the M146/M147 gates,
now that `newCDPSession` works (gate simplification, no engine change
— the retired phases must NOT be counted as lost coverage; the gates
still assert the same behavior via `newCDPSession`). M151 CORS Tier 3
(the headline): `fetch()` mode `no-cors` → opaque filtered response
(TypeError for non-safelisted methods / `redirect: "manual"`,
request-no-cors header guard, same-origin no-cors resolves `basic`
with body+headers intact, cross-origin no-cors resolves `opaque`:
type `"opaque"`, status 0, `ok` false, `url` `""`, empty headers,
null body, no CORS check on the response) + XHR cross-origin over
real CORS (mode `"cors"`, preflight iff unsafe method/headers with
the shared cache, `Origin` on the tainted hop, credentials `Include`
iff `withCredentials`, `getResponseHeader`/`getAllResponseHeaders`
read CORS-filtered headers, failure shape identical to today's
rejection). Shared helper `maybe_preflight` in `cors.rs`. Eval:
`docs/CORS_TIER3_EVALUATION.md`.
Freshest driver set: `~/workspace/m151-logs-v/`.

**M151 baseline (parent-verified, the numbers to beat or match):**
battery default **1728/0** (re-run; as-run 1727/1 stale test),
realtext **1748/0**, nodefault **1728/0**, stub **66/0**,
TND **73/47** (failed set identical to M150), fuzz **2000/2000**
0 panics, M11 ✓✓; regressions **179/179 as-run**; raw **16/16**;
Gate 3 **23/23**; probe 11/11 both drivers; jscompat **78/0/0**
both drivers; CDP methods **84 / 15 domains** (83 → 84 via M148);
BiDi arms **39**. Cors-fetch gate **26/26 BiDi + 25/25 CDP**;
XHR gate **18/18 both**. M151 binary (reference):
debug `e2160e19…`, release `cce2fa20…`.

## §3. Deliverables (in order)

### 3.1 Re-audit the matrix — `docs/TEST_CAPABILITY_MATRIX.md`
Read every row touched by the §2 delta from SOURCE (cite file +
symbol): CORS Tier 3 (fetch no-cors opaque, XHR cross-origin),
`@supports`, windows-1252, `Emulation.setTimezoneOverride`,
`navigator.clipboard`, `HTMLMediaElement`, `Target.attachToBrowserTarget`
(CDP-surface). Add rows for genuinely new capabilities (CORS Tier 3
no-cors + XHR cross-origin; the five M147 gaps if not already rows);
mark M148 explicitly as CDP-only. Re-verify the 40 already-VERIFIED
rows by RUNNING their tests: a previously-VERIFIED row that now FAILS
is a REGRESSION FINDING — report it in §12 with its log, do NOT
silently change its status (status changes on regressions are the
parent's call). The M150 gate simplification must not lose coverage:
confirm each retired raw-WS phase still has its assertion via
`newCDPSession` (cite the gate log).

### 3.2 Flips — via `tests/smoke/gate-capability.py flip` ONLY
Flip a row to VERIFIED only with a passing test log as evidence
(`--log` + `--evidence` must match the log verbatim — see run 1 §9
for the exact invocation). Then update that row's Status column by
hand. Run `check` after every batch — it must print OK (169+
features agree). Do NOT flip from source reads, and do NOT flip the
broad "GlobalEventHandlers" row (only the gated sub-behaviour counts,
per run 1 §9). Do NOT flip engine rows for M148 (CDP-only) or M149
(client pin).

### 3.3 Re-run everything — new log dir `~/workspace/testcap4-logs-v/`
Battery (`--no-fail-fast`), regressions, raw, Gate 3, smoke 11×2 (reuse
the existing probe scripts), Wikipedia probe (separate; baseline NOT
changed), M113–M151 gates that ride the regression glob, benchmarks
(goto-timing debug + release, `veyra bench`). If a run goes red,
report it red with the log evidence; one documented re-run with cause
is allowed — never silently re-run to green. The Wikipedia probe's
10 s gate failed on live-network slowness in runs 2 and 3 (§10.4 /
§11.5); if it fails again, do the parent's 30 s confirmation run and
classify it the same way — do NOT re-baseline the probe.

### 3.4 `docs/TEST_RESULTS.md` — append §12 (do NOT touch §§1–11)
§12 records: environment (same §1 format), suite tallies vs the §2
M151 baseline, smoke table (22 rows), Wikipedia numbers, M147–M151
gate results, benchmark tables, DEFERRED count, regressions found,
and a "§12.9 — Parent verification" section left EMPTY for the parent.

### 3.5 `docs/TESTING_STRATEGY.md` — update ONLY where reality changed
CORS Tier 3 (no-cors opaque + XHR cross-origin), the M147 gaps,
`Target.attachToBrowserTarget` (CDP-only), the M150 gate
simplification (`newCDPSession` replaces raw-WS phases), the
Puppeteer 25.19.0 pin. Everything else stays.

### 3.6 Gating state
`docs/TEST_CAPABILITY_STATE.json` via the flip tool only (plus the
hand-rename rule from run 1 §9 if a row must be reworded: rename
consistently in matrix + state, then `check` must pass).

## §4. Known findings / watch items (report, do NOT fix, do NOT dodge)

- **`m12_probe_layouts_stay_out_of_phases` flake** (known since
  run 3): failed battery default in run 3 (passed alone 1/1 and
  package 125/125); appeared in M150's nodefault as-run and was
  gone in M151. If it appears again, classify it the same way
  (isolated flake, re-run alone + package) — do NOT call it a
  regression without the re-run evidence.
- **M151 battery default as-run 1727/1 ("stale test"):** the eval
  says the default phase was re-run after the fix (1728/0). Read
  the eval's note (§7) for what the stale test was; if the same
  failure appears in this run, report whether it is the same
  stale test or something new.
- **M146 open watch items:** the auth race in `veyra both` mode
  and the M123 retry guard remain open (parent-side). M148 closed
  the `Target.attachToBrowserTarget` item — record that it is now
  built, do not re-open it.
- **M149 pin bump (Puppeteer 25.19.0):** if any BiDi gate fails
  in a way that smells like a client-version difference, say so
  with the log — do NOT work around it by pinning back.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §5. Execution rules

- Log dir: `~/workspace/testcap4-logs-v/` (NEW). Copy ALL FOUR drivers
  from `~/workspace/m151-logs-v/` (battery, regressions, raw, gate3)
  and update `L=` in EVERY one to the new dir BEFORE the first run,
  then diff all four against the M151 originals (M80 lesson).
- Build FIRST: `export PATH="$HOME/.cargo/bin:$PATH" && cd ~/workspace/veyra &&
  cargo build --offline` (debug + release, the BINARY — gate scripts do
  not rebuild). Run suites SEQUENTIALLY; never start a second cargo run
  beside a live one. Every `muse.exec` is a fresh shell: prefix the PATH
  export + `cd` in the SAME command as every cargo invocation.
- Battery runs use `--no-fail-fast`. Keep verification logs OUT of /tmp.
- No engine changes. No mocks. No edits to existing regression scripts
  except copying them to the new log dir. New test scripts only.
- During long verification, check the run logs directly on a timer —
  do NOT trust a background reminder to survive a restart (M146
  lesson; a runtime restart already killed testing #1's regressions
  driver in run 3).
- Brevity guard: all long output goes to log files; the report-back to
  the parent is ONE concise message (what shipped, files, measured
  numbers only, no pasted logs).

## §6. Report-back (one message)

Shipped files (with sizes), matrix flips (old → new VERIFIED count),
smoke table summary (x/22), Wikipedia numbers, battery/regressions/
raw/Gate 3 tallies vs the §2 baseline, benchmark summary, DEFERRED
count, any FAIL/BLOCKED/regression finding with its log path. No log
paste. No claim beyond what ran.
