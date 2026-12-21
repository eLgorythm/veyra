# JAVASCRIPT COMPAT PLAN — RE-RUN 4 (after the M154–M160 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by the Veyra parent (2026-12-02 ~22:09 WIB, after
M160 DONE & verified). This is testing #3 of 3 in re-run 6 (same scope as
the 2026-11-22, 2026-11-29, 2026-11-30 and 2026-11-30 runs,
re-baselined to the current state). Testing #1 (capability-aware
re-run) is DONE & verified (matrix 187 / VERIFIED 57, all suites
matching the M160 baseline). Testing #2 (automation compat audit)
is DONE & verified (BiDi 22/22 + CDP 22/22, CDP 91 methods / 16
domains, BiDi 39 arms, ax gate 44/44, userContext gate 12/12,
cross-check 9/9 with `<th>`). Do NOT start this phase until
testing #2's builder has finished and the parent has verified it
(suites run SEQUENTIALLY; never two cargo runs at once).

## §0. Binding rules (unchanged since run 1)

El's spec (2026-11-21 10:40) still binds: audit first from source; test
only what exists; not-implemented is NOT a failure; NO mocks; NO claiming
support from API/structure alone; NO engine changes to pass tests; NO
changing or deleting existing regression tests without a clear technical
reason; all results reproducible; VERIFIED only from relevant tests that
passed — NEVER from source existing; DEFERRED is neither PASS nor FAIL
and never fails CI. Full rules:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/test-capability-audit-2026-11-21.md`.
Run-5 plan: `docs/JAVASCRIPT_COMPAT_PLAN_RERUN3.md`.
Run-5 log dir: `~/workspace/jscompat4-logs-v/`.

## §1. Run-5 baseline (2026-11-30 ~18:35 WIB, parent-verified)

- **Both paths IDENTICAL, GREEN: BiDi 80/0/0, CDP 80/0/0**
  (`{"ok":true,"passed":80,"failed":[],"deferred":[]}` in both path
  logs); cross-path `veyra both` **6/6**. DEFERRED 0. All seven
  areas GREEN.
- Per-section checks (both logs, identical): A 11, B 10, C 4, D 11,
  E 12, F 24, G 8 = 80. §I table 91 rows vs 80 checks — the same
  11-row gap as runs 3–4 (6 cross-path rows in `jscompat-both.log`,
  4 C rows sharing 1 combined check, 3 navigator rows sharing
  2 checks).
- **F1–F4 + G2 stay CLOSED:** the four PASS lines exist in BOTH
  logs (in the `.err` files — the per-check PASS lines live in
  stderr, the JSON summary in stdout; same family as the run-5
  `page.content()` correction); G2 re-probed at 0 ms TWICE, both
  exit 0, `polling_order: "sync,promise,queue,timeout"`,
  cross-path 6/6 at 0 ms (the 300 ms workaround stays removed).
  N1/N2 re-confirmed via diag3 (same-evaluate `/` vs later
  `/pushed3`; after back: evalMarker `<wiped>`, popMarker
  `popstate:/`). N3 re-confirmed via phase 2's fresh probe (BiDi
  no message, CDP message, columnNumber 6 both).
- **The two no-cors checks (run 4, M151):** `(F) fetch no-cors
  cross-origin resolves opaque` and `(F) fetch no-cors
  same-origin resolves basic with body + headers` — exact marker
  assertions in the scripts
  (`nocors-x:opaque:0:false::null:` and
  `nocors-same:basic:200:true:application/json:{"hello":"world","n":42}`).
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §2. What changed since run 5 — the M154–M160 delta (audit these)

**M160 `location.pathname` sync after `pushState`** (eval:
`docs/LOCATION_PUSHSTATE_SYNC_EVALUATION.md`, gate 10/10 both,
phase 1 §14.6): `location.pathname` / `history.length` /
`history.state` are now synchronized in the SAME script after
`pushState`/`replaceState`. This **CLOSES the jscompat N1 note**:
N1 used to read "`location.pathname` is stale only when read in
the SAME evaluate as the pushState". After M160 the same-evaluate
read reflects the pushState. **EXPECTED CHANGE in diag3:** the
N1 same-evaluate value is now `/pushed3` (was `/` in runs 3–5);
the later-evaluate value stays `/pushed3`. Record the new
diag3 N1 values as the run-6 baseline — this is an expected
change from a shipped milestone, NOT a regression. Do NOT add a
new jscompat row for the sync — the M160 gate (10/10 both) is
the engine evidence and phase 1 already flipped the matrix
row; the diag3 N1 change is this phase's observable.

**M154–M159 are NOT jscompat rows** (table/label IDL, userContext
on BiDi payloads, nested-table parser fix, live collections,
meter/progress/output value IDL): they are covered by gates in
phase 1 (§14.6) and the matrix, not by these scripts. Do NOT
add rows for them here.

**Expected headline: 80/0/0 both paths, 6/6 cross-path, DEFERRED 0**
— no new rows, no merges, no splits. If any check fails, that is a
REGRESSION FINDING — report it with its log, do NOT adjust the
script to make it pass and do NOT silently drop the row.

## §3. Deliverables (in order)

### 3.1 Re-run the suite — new log dir `~/workspace/jscompat5-logs-v/`
- Both path scripts (`jscompat-bidi.mjs`, `jscompat-cdp.mjs`) +
  cross-path `jscompat-both.mjs` (6/6 at 0 ms after goto) +
  the G2 diag probe `jscompat-diag-both8.mjs` at
  `BOTH7_SLEEP_MS=0` TWICE (logs `jscompat5-diag-g2-0ms.log` +
  rerun) + `jscompat-diag3.mjs` for N1/N2 (log
  `jscompat5-diag3.log`).
- If a run goes red, report it red with the log evidence; one
  documented re-run with cause is allowed — never silently re-run
  to green.

### 3.2 `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` — re-baseline
Headline + §J to run 6 (run-5 numbers kept as baseline wherever a
row changed); the 78 → 80 reconciliation text stays (it is run 4's
history); add a run-6 reconciliation line (expected: no change,
80 = 80) AND update the N1 note to the M160 values
(same-evaluate `/pushed3`). The run-2/run-3/run-4/run-5 sections
stay untouched. A "Parent verification (testing side, re-run 6)"
section at the end is left EMPTY for the parent.

### 3.3 Script changes
**None expected.** The only permitted script change is a fix the
run itself forces for a documented technical reason (e.g. a
fixture port or a stale comment) — document it in the script and
in the doc. No new checks, no renumbering.

## §4. Known findings / watch items (report, do NOT fix, do NOT dodge)

- **G2 is a diag probe, not a numbered main-script check** (run 2
  and run 3): "awaitPromise" appears in NEITHER run's main
  per-path logs — the G2 evidence is the diag probes. Keep it
  that way; do not add it as a numbered check.
- **N1 changes in this run (M160) — expected, not a regression**
  (§2). If diag3 shows same-evaluate `/pushed3`, that is the
  M160 fix working. If it still shows `/`, that is a REGRESSION
  FINDING against the M160 gate — report it, do not adjust.
- **M146/M148 open watch items** (auth race in `veyra both`,
  M123 retry guard) remain open, parent-side. Do not re-open
  `Target.attachToBrowserTarget` (closed by M148).
- **TND note (from phase 1):** the M153 eval's TND figure 103/52
  is WRONG — the failed-sum is 103/47 (verified from the m152,
  m153, run-5 and run-6 logs). Do not quote 103/52 anywhere in
  this phase's docs.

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
- Keep verification logs OUT of /tmp. No engine changes. No mocks.
  No edits to existing jscompat scripts except the §3.3 exception.
- During long verification, check the run logs directly on a timer
  — do NOT trust a background reminder to survive a restart (M146
  lesson).
- Brevity guard: all long output goes to log files; the report-back
  to the parent is ONE concise message (what shipped, files,
  measured numbers only, no pasted logs).

## §6. Report-back (one message)

Shipped files (with sizes), BiDi x/0/0 + CDP x/0/0, cross-path
x/6, per-section check counts (A–G), F1–F4 PASS lines in both logs
(note whether they were in `.log` or `.err`), G2 diag probes
(sleepMs 0, polling order, twice), diag3 N1/N2 values vs run 5
(same-evaluate expected `/pushed3` now), N3 via phase 2's probe,
DEFERRED count, any FAIL/BLOCKED/regression finding with its log
path. No log paste. No claim beyond what ran.
