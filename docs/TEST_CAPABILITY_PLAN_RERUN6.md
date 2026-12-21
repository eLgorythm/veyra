# TEST CAPABILITY PLAN — RE-RUN 6 (after the M154–M160 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by the Veyra parent (2026-12-02 ~22:09 WIB, after
M160 DONE & verified). This is testing #1 of 3 in re-run 6 (same scope as
the 2026-11-22, 2026-11-29, 2026-11-30 and 2026-11-30 runs,
re-baselined to the current state). Testing #2 (automation compat audit)
and testing #3 (JS standard compat) run AFTER this one, each with its
own plan — do NOT start them here.

## §0. Binding rules (unchanged since run 1)

El's spec (2026-11-21 10:40) still binds: audit first from source; test
only what exists; not-implemented is NOT a failure; NO mocks; NO claiming
support from API/structure alone; NO engine changes to pass tests; NO
changing or deleting existing regression tests without a clear technical
reason; all results reproducible; VERIFIED only from relevant tests that
passed — NEVER from source existing; DEFERRED is neither PASS nor FAIL
and never fails CI. Full rules:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/test-capability-audit-2026-11-21.md`.
Run-5 plan: `docs/TEST_CAPABILITY_PLAN_RERUN5.md`.
Run-5 log dir: `~/workspace/testcap5-logs-v/`.

## §1. Run-5 baseline (2026-11-30 ~18:10 WIB, parent-verified)

- Matrix **181 features, VERIFIED 50** (IMPLEMENTED 100, PARTIAL 11,
  NOT_IMPLEMENTED 18, BLOCKED 2, DEFERRED 0). `check` OK: 181 agree.
- Suite vs baseline M153: battery default 1761, realtext 1781,
  nodefault 1761, stub 66; TND 103/47; fuzz 2000/2000; M11 ✓✓;
  regresi 180/180; raw 16/16; Gate 3 23/23; smoke 22/22.
  Wikipedia gate 10 dtk LOLOS (9.897 ms / 146.858).
- **CDP 91 methods / 16 domains, BiDi 39 arms** (corrected twice
  during run 5: 92, then 94, then 91 — 106 dispatch strings
  minus 15 real events; the run-2 "14 events" list contained 3
  phantom names and missed 3 real ones). Do NOT recount CDP
  here — testing #2 does the recount (expected: still 91/16,
  M154–M160 added no protocol methods).
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §2. The new baseline — M160 (2026-12-02 ~22:05 WIB, parent-verified)

Eval: `docs/LOCATION_PUSHSTATE_SYNC_EVALUATION.md` (§7 = PASS parent).
M160 = `location.pathname` / `history.length` / `history.state`
synchronized in the SAME script after `pushState`/`replaceState`
(`runtime.rs` cell `history_index` + pure helper
`fold_history_action`; `bindings.rs` synchronous fold in
`push_or_replace_state`; `lib.rs` engine-api threading the index
through `install_runtime_hooks` + arm drain). Gate **10/10 CDP +
10/10 BiDi**, negctl 4/10 both (checks 6/7/8/10 pass by design —
old async behaviour pinned).

**Baseline M160 (the numbers this run must match):** battery
**1821/1841/1821/66**, TND **103/47**, fuzz **2000/2000**, M11 ✓✓,
cross-check **5652**; regresi **193/193**; raw **16/16**; Gate 3
**23/23**; probe modern **11/11** both drivers + old **3/3**;
jscompat **80/0/0 + 6/6**; `veyra-js --lib` **289/289**. Binary
debug `3f9070e2…` / release `5332bcac…`, preserved in
`~/workspace/m160-logs-v/` (`veyra-m160-debug-preserved` +
`veyra-m160-release-preserved`).

Known M160-era quirks (not findings unless they recur here):
the first regression driver died mid-run (VM restart) at
modern-probe 34/193 and was resumed for the remaining 159
scripts; the old-probe wikipedia screenshot flaked 2/3 as-run
and passed 3/3 on an independent re-run.

## §3. What changed since run 5 — the M154–M160 delta (audit these)

Read the M154–M160 eval docs in `docs/` for the exact gate
evidence (M160 eval named in §2; the M154–M159 evals sit
beside their `M{n}_PLAN.md` files). Flip ONLY with a passing
log from THIS run.

- **M154 table/label IDL** (gate 30/30 CDP + 27/27 BiDi):
  `table.rows`, `caption`, `tHead`, `tFoot`, `tBodies`, row and
  cell indices, `label.htmlFor`, `label.control`, `.labels` on
  seven constructors. The matrix rows `input.labels` /
  `label.control` / `label.htmlFor` were NOT_IMPLEMENTED in
  run 5 — flip candidates with this gate as evidence. Check
  the table IDL rows too (they may have been IMPLEMENTED or
  NOT_IMPLEMENTED — audit, don't assume).
- **M155 userContext on BiDi payloads** (gate 12/12 over raw
  WebSocket, since Puppeteer 25.19.0 cannot surface the field):
  `userContext` now rides on every BiDi payload carrying
  context (create result, five navigation events, four network
  events plus blocked variants, `WindowRealmInfo`). The
  `DedicatedWorkerRealmInfo` deliberately has no such field
  (the spec gives it none — a deliberate non-gap, with a unit
  test pinning its absence). Matrix row(s) for userContext are
  flip candidates with the raw-WS gate as evidence (same
  precedent as the CDP-only ax-tree flip in run 5: a gate the
  client libraries cannot surface is still a flip when the
  gate log passes).
- **M156 parser fix** (gate 6/6 both): the two in-table arms
  in `tree_builder.rs` now call `reset_insertion_mode()`
  instead of hard-setting InBody — a `<tr>` after a cell
  containing a nested table is no longer dropped. No new
  feature row expected; check whether any matrix row covers
  nested-table parsing and verify it still holds.
- **M157 table/label mutation methods** (gate 26/26 CDP +
  25/25 BiDi): the twelve table and label mutation methods.
  New/changed rows — audit the matrix for the mutation-method
  rows and flip with this gate as evidence.
- **M158 live HTMLCollection/NodeList** (gate 20/20 CDP +
  19/19 BiDi): live collections, plus the follow-up making
  `HTMLCollection` iterable (real scripts spread collections).
  Rows for live collections are flip candidates. The M158
  follow-up also retired only the genuinely stale demands in
  seven old scripts — do NOT touch those scripts here; this
  phase re-runs them as they stand.
- **M159 meter/progress/output value IDL** (gate 12/12 both):
  `meter`/`progress`/`output` value IDL per HTML §4.10.12–14
  (`parse_html_float` / `format_js_number` / `meter_values` /
  `progress_values` / `arg_double` in `bindings.rs`, per-node
  `OutputState` in `runtime.rs`). New rows.
- **M160 location.pathname sync after pushState** (gate 10/10
  both — §2): `location.pathname` / `history.length` /
  `history.state` in the same script after pushState. Rows for
  `location.pathname` are flip candidates. NOTE for phase 3,
  NOT this phase: the jscompat N1 note changes (same-evaluate
  pathname now reflects pushState) — do NOT touch jscompat
  docs or scripts here; testing #3 handles it.
- **No new CDP methods, no new BiDi arms** in M154–M160 (all
  engine/IDL work). `veyra-js --lib` grew 242 → 289 across
  the arc (M158: 273, M159: 285, M160: 289) — the battery's
  lib-test totals are part of the suite comparison; report
  them from the logs.

## §4. Deliverables (in order)

### 4.1 Re-run the suite — new log dir `~/workspace/testcap6-logs-v/`
- Copy ALL FOUR drivers from `~/workspace/m160-logs-v/` and
  update `L=` in EVERY one before the first run; diff all four
  against the M160 originals (the M80 lesson: only updating
  one driver overwrites the previous milestone's logs).
  `check` the matrix/state BEFORE running (expect OK 181
  agree — if there is drift, reconcile per the run-3
  precedent: the matrix is right, the state is stale, §3.0 of
  the run doc).
- Battery (all four drivers, `--no-fail-fast`), TND, fuzz,
  M11, regressions (193), raw (16), Gate 3 (23), smoke 11×2,
  Wikipedia gate (10 dtk) + regression copy, the M154–M160
  gates as evidence for flips (re-run them from this run's
  log dir where the gate script lives in the repo; do NOT
  cite the milestone gate logs as this run's evidence).
- If a run goes red, report it red with the log evidence; one
  documented re-run with cause is allowed — never silently
  re-run to green.

### 4.2 `docs/TEST_CAPABILITY_MATRIX.md` — append a run-6 block in §8
New/changed rows with the flip evidence (gate + log path);
keep the run-5 block untouched.

### 4.3 `docs/TEST_CAPABILITY_STATE.json`
`check` OK at the end (N agree, N = new feature count).
Every VERIFIED row must have `last_result: PASS`.

### 4.4 `docs/TEST_RESULTS.md` — append §14 (do NOT touch §§1–13)
§14 records: matrix delta, suite vs baseline M160 (every
tally from this run's logs), flips with evidence, Wikipedia,
TND, any finding / flake / watch item, and a "§14.9 — Parent
verification" section left EMPTY for the parent.

### 4.5 `docs/TESTING_STRATEGY.md`
Update the sections the delta touches (§D CORS untouched;
add/extend the sections for table/label IDL, live
collections, meter/progress/output, location.pathname sync
as needed).

## §5. Execution rules

- Build FIRST: `export PATH="$HOME/.cargo/bin:$PATH" && cd
  ~/workspace/veyra && cargo build --offline` (debug + release,
  the BINARY — gate scripts do not rebuild). Verify the built
  shas reproduce the M160 preserved binaries (`3f9070e2…` /
  `5332bcac…`) before the first gate; if they don't, say so
  with both shas — do NOT silently proceed on a different
  binary. Run suites SEQUENTIALLY; never start a second cargo
  run beside a live one. Every `muse.exec` is a fresh shell:
  prefix the PATH export + `cd` in the SAME command as every
  cargo invocation.
- Keep verification logs OUT of /tmp. No engine changes. No
  mocks. No edits to existing audit/regression scripts except
  copying them to the new log dir.
- **Do NOT build any new compatibility test in this phase.**
  El authorized new tests only under a report-first rule, and
  the missing-tests audit is a separate phase AFTER the three
  re-run phases — its output is a LIST, not tests. This phase
  only re-runs what exists.
- During long verification, check the run logs directly on a
  timer — do NOT trust a background reminder to survive a
  restart (M146 lesson; the M159/M160 watchdogs are the
  working pattern, not a one-shot timer).
- Brevity guard: all long output goes to log files; the
  report-back to the parent is ONE concise message (what
  shipped, files, measured numbers only, no pasted logs).

## §6. Report-back (one message)

Shipped files (with sizes), matrix X → Y features / VERIFIED
A → B, `check` OK (N agree), battery default/realtext/
nodefault/stub passed-sums vs baseline M160, TND, fuzz,
M11, regressions x/193, raw x/16, Gate 3 x/23, smoke x/22,
Wikipedia gate ms + bodyChars, flips with their gate evidence
(gate tallies + log paths), any FAIL/BLOCKED/regression finding
with its log path. No log paste. No claim beyond what ran.
