# TEST CAPABILITY PLAN — RE-RUN 5 (after the M152–M153 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by El (2026-11-30 17:28 WIB, after M153 DONE &
verified). This is testing #1 of 3 in the re-run (same scope as the
2026-11-22, 2026-11-29 and 2026-11-30 runs, re-baselined to the current
state). Testings #2 (automation compat audit) and #3 (JS standard
compat) run AFTER this one, each with its own plan — do NOT start them
here.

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
Run 4 plan: `docs/TEST_CAPABILITY_PLAN_RERUN4.md`.

## §1. Run-4 baseline (2026-11-30 ~09:00 WIB, parent-verified)

- Matrix: 176 features, **VERIFIED 47** (IMPLEMENTED 99, PARTIAL 11,
  NOT_IMPLEMENTED 17, BLOCKED 2). `gate-capability.py check` prints
  OK (176 agree) at run-5 start — no drift to reconcile.
  `TEST_RESULTS.md` §§1–12 is the record — DO NOT rewrite it; append
  §13. Run-4 log dir: `~/workspace/testcap4-logs-v/`.
- Suites at run 4: battery 1728/1748/1728/66, TND 73/47, fuzz
  2000/2000, regressions 179/179, raw 16/16, Gate 3 23/23, smoke
  22/22, probe 11/11, jscompat 80/0/0 both + 6/6, CDP 84 methods /
  15 domains, BiDi 39 arms. All three phases GREEN, no engine
  findings, no regressions.
- Wikipedia probe: separate from smoke; baseline NOT changed
  (~109k = `innerText`, ~146k = `textContent`).

## §2. What changed since run 4 — the M152–M153 delta (audit these)

**M152 CORS 3 follow-up** (eval: `docs/CORS3_FOLLOWUP_EVALUATION.md`).
Closes the three open M151 follow-ups WITH CODE, plus the M144 §5.3
tail item WITHOUT code:
1. `Response.redirected` — one bool plumbed through `FetchResult`.
2. `Response.clone()` — a shared object builder
   (`build_response_object`).
3. XHR `setRequestHeader` forbidden rejection — XHR §3.5.2 step 5
   added (after the SyntaxError checks).
4. **M144 §5.3 — CLOSED as a non-gap** (no code), pinned by gate
   check R6. (Note: Veyra's `Headers` has only `get`/`has` (M83
   Tier 1) — read the eval §4.1 for exactly what R6 pins.)
M152 suites: battery **1730/1750/1730/66** (+2 per phase = the two
new tests), regressions **178/179 as-run; 179/179 effective**,
jscompat 80/0/0 both + 6/6, fuzz 2000/2000, M11 ✓✓, probes modern
11/11 both, old 3/3.

**M153 Accessibility tree** (eval:
`docs/ACCESSIBILITY_TREE_EVALUATION.md`). A real accessibility tree:
new CDP `Accessibility` domain with **8 methods** —
`enable`, `disable`, `getPartialAXTree`, `getFullAXTree`,
`getRootAXNode`, `getAXNodeAndAncestors`, `getChildAXNodes`,
`queryAXTree` — built from the DOM plus computed style (no geometry,
no events, Tier 1). Tree builder in
`crates/veyra-engine-api/src/ax.rs` (new): AccName 1.2 name
computation, HTML-AAM implicit roles, Tier 1 properties, pruning.
The tree is rebuilt statelessly on every call; `AXNodeId`s are
per-build counters in document order, deterministic for an unchanged
document. Gate `playwright-ax-tree.mjs` (CDP-only): **44/44**
(37 named checks). Negctl is a REAL re-run against the preserved
M152 binary: **2/44** — check 13 (display:none omission) passes
vacuously, check 37 (ariaSnapshot oracle) passes by design; the
other 42 fail, 41 with `Method not found` (-32601).
Freshest driver set: `~/workspace/m153-logs-v/` (the eval also cites
`~/workspace/m153-logs/gate-ax.log` — check that dir too if the
gate log is not in `m153-logs-v/`).

**M153 baseline (parent-verified, the numbers to beat or match):**
battery default **1761/0 effective** (as-run 1761/0 — default was
clean; nodefault as-run 1760/1, the one failure the known m12 flake,
isolated re-run 1/1 pass), realtext **1781/0**, nodefault
**1761/0 effective**, stub **66/0**, TND **103/52** (failed set
IDENTICAL to M152's — the +30 passed are the ax tests), fuzz
**2000/2000** 0 panics (slowest 940 µs #1710), M11 ✓✓;
regressions **180/180** (179 → 180, the ax gate enters via the
globs); raw **16/16**; Gate 3 **23/23**; probe modern 11/11 both +
old 3/3; jscompat **80/0/0** both + 6/6; CDP methods **92 / 16
domains** (84 → 92, 15 → 16); BiDi arms **39** (unchanged);
cross-check **5472** (M152: 5349; delta +123 = 31+31+31+0+30,
exactly the new tests); `veyra-js --lib` 242/242. New tests: 30
engine-api unit tests (`ax::tests`; `veyra-engine-api --lib`
39/39: 9 pre-existing + 30 ax) + 1 devtools integration test
(`ax_get_partial_tree_all_three_ids`).

**TND discrepancy to resolve from the logs:** the run-5 handoff
quoted TND 103/47, but the M153 eval says **103/52** with the failed
set identical to M152's. The eval + the `m152-logs-v/` TND log
decide — verify the failed set against M152's and report which
number is right. Do NOT silently adopt either.

## §3. Deliverables (in order)

### 3.1 Re-audit the matrix — `docs/TEST_CAPABILITY_MATRIX.md`
Read every row touched by the §2 delta from SOURCE (cite file +
symbol): the three M152 items (`Response.redirected`,
`Response.clone()`, XHR `setRequestHeader` forbidden rejection),
the M144 §5.3 non-gap (record it as CLOSED-as-non-gap with gate R6
as the pin — do NOT write it up as an implemented feature), and the
Accessibility domain (add rows: one per CDP method as CDP-surface,
plus capability rows for the tree itself — name computation,
roles, pruning, stateless rebuild). Re-verify the 47
already-VERIFIED rows by RUNNING their tests: a previously-VERIFIED
row that now FAILS is a REGRESSION FINDING — report it in §13 with
its log, do NOT silently change its status (status changes on
regressions are the parent's call). **Do NOT flip engine rows for
the Accessibility methods** — they are CDP-surface, same rule as
M146's CDP auth stage and M148's `attachToBrowserTarget`: record
them, gate them (44/44), do not present them as engine flips.

### 3.2 Flips — via `tests/smoke/gate-capability.py flip` ONLY
Flip a row to VERIFIED only with a passing test log as evidence
(`--log` + `--evidence` must match the log verbatim — see run 1 §9
for the exact invocation). Then update that row's Status column by
hand. Run `check` after every batch — it must print OK (176+
features agree). Do NOT flip from source reads, and do NOT flip the
broad "GlobalEventHandlers" row (only the gated sub-behaviour counts,
per run 1 §9). Expected flips: the three M152 items (if their gates
pass in this run) and any Accessibility capability row whose
behaviour is gated end-to-end (the 44/44 gate is CDP-only evidence —
a capability row flips only if the gate log covers that row's claim;
if the gate covers only the protocol surface, the row stays
IMPLEMENTED with the gate cited, same as the CORS row in run 4).

### 3.3 Re-run everything — new log dir `~/workspace/testcap5-logs-v/`
Battery (`--no-fail-fast`), regressions, raw, Gate 3, smoke 11×2 (reuse
the existing probe scripts), Wikipedia probe (separate; baseline NOT
changed), M113–M153 gates that ride the regression glob (including
the new ax gate), benchmarks (goto-timing debug + release,
`veyra bench`). If a run goes red, report it red with the log
evidence; one documented re-run with cause is allowed — never
silently re-run to green. The Wikipedia probe's 10 s gate failed on
live-network slowness in runs 2 and 3 (§10.4 / §11.5) but PASSED
at 10 s in run 4 (9,420 ms) — if it fails again, do the parent's
30 s confirmation run and classify it the same way — do NOT
re-baseline the probe.

### 3.4 `docs/TEST_RESULTS.md` — append §13 (do NOT touch §§1–12)
§13 records: environment (same §1 format), suite tallies vs the §2
M153 baseline, smoke table (22 rows), Wikipedia numbers, M152–M153
gate results, benchmark tables, DEFERRED count, regressions found,
the TND 103/52-vs-103/47 resolution, and a "§13.9 — Parent
verification" section left EMPTY for the parent.

### 3.5 `docs/TESTING_STRATEGY.md` — update ONLY where reality changed
Accessibility domain (Tier 1, CDP-only, 44/44 gate, negctl 2/44),
the M152 closures (`Response.redirected`, `Response.clone()`,
`setRequestHeader` forbidden rejection, M144 §5.3 non-gap), the
M153 DOM gaps (§4, recorded not fixed). Everything else stays.

### 3.6 Gating state
`docs/TEST_CAPABILITY_STATE.json` via the flip tool only (plus the
hand-rename rule from run 1 §9 if a row must be reworded: rename
consistently in matrix + state, then `check` must pass).

## §4. Known findings / watch items (report, do NOT fix, do NOT dodge)

- **Two old DOM gaps found during M153 gating (NOT to fix here —
  record accurately, do not claim them):** (a) `<th>` crashes
  Playwright's `ariaSnapshot` distiller (table-structure IDL not
  yet present); (b) `input.labels` / `label.control` /
  `label.htmlFor` not implemented (the distiller shows a labelled
  textbox as unnamed; the CDP tree itself is unaffected). If the
  matrix has rows touching tables or labels, their status must
  reflect these gaps honestly — a row that claims label support
  from the CDP tree alone is wrong.
- **`m12_probe_layouts_stay_out_of_phases` flake** (known since
  run 3): appeared in M153's nodefault as-run (1760/1), isolated
  re-run 1/1 pass. If it appears again, classify it the same way
  (isolated flake, re-run alone + package) — do NOT call it a
  regression without the re-run evidence.
- **M152 regressions as-run 178/179:** one as-run failure with an
  effective 179/179. Read the M152 eval for what it was; if the
  same failure appears in this run, report whether it is the same
  one or something new.
- **M146/M148 open watch items:** the auth race in `veyra both`
  mode and the M123 retry guard remain open (parent-side). Do not
  re-open `Target.attachToBrowserTarget` (closed by M148, exercised
  in run 4 phase 2).
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §5. Execution rules

- Log dir: `~/workspace/testcap5-logs-v/` (NEW). Copy ALL FOUR drivers
  from `~/workspace/m153-logs-v/` (battery, regressions, raw, gate3)
  and update `L=` in EVERY one to the new dir BEFORE the first run,
  then diff all four against the M153 originals (M80 lesson).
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
raw/Gate 3 tallies vs the §2 baseline, the TND resolution (103/52
vs 103/47 — which is right, from which log), benchmark summary,
DEFERRED count, any FAIL/BLOCKED/regression finding with its log
path. No log paste. No claim beyond what ran.
