# JAVASCRIPT COMPAT PLAN — RE-RUN 3 (after the M152–M153 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by El (2026-11-30 17:28 WIB, after M153 DONE &
verified). This is testing #3 of 3 in re-run 5 (same scope as the
2026-11-22, 2026-11-29 and 2026-11-30 runs, re-baselined to the current
state). Testing #1 (capability-aware re-run) is DONE & verified
(matrix 181 / VERIFIED 50, all suites matching the M153 baseline).
Testing #2 (automation compat audit) runs BEFORE this one — do NOT
start this phase until testing #2's builder has finished and the
parent has verified it (suites run SEQUENTIALLY; never two cargo
runs at once).

## §0. Binding rules (unchanged since run 1)

El's spec (2026-11-21 10:40) still binds: audit first from source; test
only what exists; not-implemented is NOT a failure; NO mocks; NO claiming
support from API/structure alone; NO engine changes to pass tests; NO
changing or deleting existing regression tests without a clear technical
reason; all results reproducible; VERIFIED only from relevant tests that
passed — NEVER from source existing; DEFERRED is neither PASS nor FAIL
and never fails CI. Full rules:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/test-capability-audit-2026-11-21.md`.
Run-4 plan: `docs/JAVASCRIPT_COMPAT_PLAN_RERUN2.md`.
Run-4 log dir: `~/workspace/jscompat3-logs-v/`.

## §1. Run-4 baseline (2026-11-30 ~09:00 WIB, parent-verified)

- **Both paths IDENTICAL, GREEN: BiDi 80/0/0, CDP 80/0/0**
  (`{"ok":true,"passed":80,"failed":[],"deferred":[]}` in both path
  logs); cross-path `veyra both` **6/6**. DEFERRED 0. All seven
  areas GREEN.
- Per-section checks (both logs, identical): A 11, B 10, C 4, D 11,
  E 12, F 24, G 8 = 80. §I table 91 rows vs 80 checks — the same
  11-row gap as run 3 (6 cross-path rows in `jscompat-both.log`,
  4 C rows sharing 1 combined check, 3 navigator rows sharing
  2 checks).
- **F1–F4 + G2 stay CLOSED:** the four PASS lines exist in BOTH
  logs; G2 re-probed at 0 ms TWICE, both exit 0,
  `polling_order: "sync,promise,queue,timeout"`, cross-path 6/6
  at 0 ms (the 300 ms workaround stays removed). N1/N2
  re-confirmed via diag3 (same-evaluate `/` vs later `/pushed3`;
  after back: evalMarker `<wiped>`, popMarker `popstate:/`).
  N3 re-confirmed via phase 2's fresh probe (BiDi no message,
  CDP message, columnNumber 6 both).
- **The two no-cors checks (run 4, M151):** `(F) fetch no-cors
  cross-origin resolves opaque` and `(F) fetch no-cors
  same-origin resolves basic with body + headers` — exact marker
  assertions in the scripts
  (`nocors-x:opaque:0:false::null:` and
  `nocors-same:basic:200:true:application/json:{"hello":"world","n":42}`).
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §2. What changed since run 4 — the M152–M153 delta (audit these)

**M152 CORS 3 follow-up** (eval:
`docs/CORS3_FOLLOWUP_EVALUATION.md`): `Response.redirected`,
`Response.clone()`, XHR `setRequestHeader` forbidden rejection,
M144 §5.3 CLOSED as a non-gap. These are **NOT jscompat rows** —
they are covered by the cors-fetch gate (32/32 BiDi + 31/31 CDP,
phase 1 §13.6). Do NOT add rows for them here. The two no-cors
checks in §1 already exercise the Response shape (type/status/ok/
url/headers/body) — verify they still pass, nothing more.

**M153 Accessibility tree** (eval:
`docs/ACCESSIBILITY_TREE_EVALUATION.md`): the tree is a
CDP-surface feature (8 methods, gate 44/44, phase 2's recount).
`page.ariaSnapshot()` is a Playwright automation API, not a
page-JS API — it is **NOT a jscompat row** either. Do NOT add an
ariaSnapshot check to these scripts. The ax tree belongs to
phase 1 (matrix) and phase 2 (CDP recount + ax gate), not here.

**Expected headline: 80/0/0 both paths, 6/6 cross-path, DEFERRED 0**
— no new rows, no merges, no splits. If any check fails, that is a
REGRESSION FINDING — report it with its log, do NOT adjust the
script to make it pass and do NOT silently drop the row.

## §3. Deliverables (in order)

### 3.1 Re-run the suite — new log dir `~/workspace/jscompat4-logs-v/`
- Both path scripts (`jscompat-bidi.mjs`, `jscompat-cdp.mjs`) +
  cross-path `jscompat-both.mjs` (6/6 at 0 ms after goto) +
  the G2 diag probe `jscompat-diag-both8.mjs` at
  `BOTH7_SLEEP_MS=0` TWICE (logs `jscompat4-diag-g2-0ms.log` +
  rerun) + `jscompat-diag3.mjs` for N1/N2 (log
  `jscompat4-diag3.log`).
- If a run goes red, report it red with the log evidence; one
  documented re-run with cause is allowed — never silently re-run
  to green.

### 3.2 `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` — re-baseline
Headline + §J to run 5 (run-4 numbers kept as baseline wherever a
row changed); the 78 → 80 reconciliation text stays (it is run 4's
history); add a run-5 reconciliation line (expected: no change,
80 = 80). The run-2/run-3/run-4 sections stay untouched. A
"Parent verification (testing side, re-run 5)" section at the end
is left EMPTY for the parent.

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
- **M146/M148 open watch items** (auth race in `veyra both`,
  M123 retry guard) remain open, parent-side. Do not re-open
  `Target.attachToBrowserTarget` (closed by M148).
- **TND note (from phase 1):** the M153 eval's TND figure 103/52
  is WRONG — the failed-sum is 103/47 (verified from the m152,
  m153 and run-5 logs). Do not quote 103/52 anywhere in this
  phase's docs.

## §5. Execution rules

- Build FIRST: `export PATH="$HOME/.cargo/bin:$PATH" && cd
  ~/workspace/veyra && cargo build --offline` (debug + release,
  the BINARY — gate scripts do not rebuild). Run suites
  SEQUENTIALLY; never start a second cargo run beside a live one.
  Every `muse.exec` is a fresh shell: prefix the PATH export +
  `cd` in the SAME command as every cargo invocation.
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
x/6, per-section check counts (A–G), F1–F4 PASS lines in both logs,
G2 diag probes (sleepMs 0, polling order, twice), diag3 N1/N2
values vs run 4, N3 via phase 2's probe, DEFERRED count, any
FAIL/BLOCKED/regression finding with its log path. No log paste.
No claim beyond what ran.
