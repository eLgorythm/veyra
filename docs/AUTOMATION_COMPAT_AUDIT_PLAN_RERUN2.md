# AUTOMATION COMPAT AUDIT PLAN — RE-RUN 4, PHASE 2 (after the M147–M151 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by El (2026-11-29, after M151 DONE & verified).
This is testing #2 of 3 in the re-run (phase 1, capability-aware,
DONE & verified 2026-11-30 ~08:45 WIB: matrix 176 features,
VERIFIED 47). Testing #3 (JS standard compat) runs AFTER this one,
with its own plan — do NOT start it here.

## §0. Binding rules (unchanged since run 1)

El's spec (2026-11-21 10:40) still binds: audit first from source; test
only what exists; not-implemented is NOT a failure; NO mocks; NO claiming
support from API/structure alone; NO engine changes to pass tests; NO
changing or deleting existing regression tests without a clear technical
reason; all results reproducible; VERIFIED only from relevant tests that
passed — NEVER from source existing; DEFERRED is neither PASS nor FAIL
and never fails CI. Full rules:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/test-capability-audit-2026-11-21.md`.
Run 2 plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN.md`.
Re-run plan (2026-11-29): `docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN.md`.

## §1. Baseline — the 2026-11-29 re-run (§11 of AUTOMATION_COMPATIBILITY.md)

- **BiDi 22/22, CDP 22/22** (run 2: 21/22 each); smoke **22/22**;
  combined gate M122 **13/13**; worker BiDi **6/6**, worker CDP
  **4/4**; both-live **4/4**. Log dir: `~/workspace/autocompat2-logs-v/`.
- **CDP 82 methods / 15 domains** (headline, run-2 convention:
  96 distinct `Domain.Method` strings in `server.rs:2137-5817`
  minus 14 events = 82; strict count 81 because `DOM.setChildNodes`
  is an event, not a method — record BOTH numbers, headline follows
  the run-2 convention so the delta stays comparable).
  **BiDi 39 arms** (session 5, browser 4, browsingContext 9,
  network 9, script 7, input 2, storage 3).
- **All three run-2 findings CLOSED** (each with its own repro):
  F1 evaluate hang in pre-existing tabs (M130) — matrix 10/10;
  F2 stale keep-alive pool reuse (M123) — idle goto now passes
  both drivers (the audit script exits 1 with 5/7 because the two
  "failures" are `goto unexpectedly succeeded` — that exit-1 IS
  the closed evidence, read the log); F3 `page.content()` (M129) —
  PASS both drivers.
- **Documented limitation (not a finding):** the exception
  asymmetry — BiDi `exceptionDetails` carries no message
  (`"Uncaught"`, columnNumber 6) while CDP carries the message
  (`description: "Error: hello-msg …"`, columnNumber 6). M131 fixed
  line/column ONLY, not the message. Re-confirm with a fresh raw
  probe, same as §11.7.
- **Recorded gap (not a finding):** Playwright 1.65.0 still cannot
  attach to an arbitrary BiDi endpoint.

## §2. What changed since the §11 baseline — the M147–M151 delta

- **M148 `Target.attachToBrowserTarget`** (eval:
  `docs/TARGET_ATTACH_BROWSER_EVALUATION.md`): a NEW CDP method —
  CDP 83 → 84. The audit must exercise it (its gate passed 9/9 in
  M148; re-run the gate or an equivalent audit probe) and recount
  it. It is CDP-surface plumbing, not an engine capability — same
  rule as M146's CDP auth stage: record it, do NOT present it as an
  engine flip.
- **M147 `Emulation.setTimezoneOverride`:** a CDP method the audit
  recount must now include (the timezone gate: 12 checks via
  `newCDPSession`, 3 error checks raw-WS — the durable M150 rule:
  gates asserting numeric CDP error codes need raw WS because
  `CDPSession.send` discards them). The other four M147 gaps
  (`@supports`, windows-1252, `navigator.clipboard`,
  `HTMLMediaElement`) are engine features, already VERIFIED in
  phase 1 — the audit only needs them where its own scripts touch
  them.
- **M149 Puppeteer pin 25.18.1 → 25.19.0:** the BiDi client the
  audit runs on. Confirm no BiDi breakage (all BiDi checks green);
  if a BiDi check fails in a way that smells like a client-version
  difference, say so with the log — do NOT work around it by
  pinning back. (Phase 1 already fixed the stale
  `probe-to-table.py:34` label to 25.19.0 — use the fixed label.)
- **M150 raw-WS retirement:** the M146/M147 gates now assert via
  `newCDPSession` instead of raw WS. The audit's own raw-WS probes
  stay raw-WS ONLY where they assert numeric error codes (see the
  timezone rule above); everything else should go through the
  normal client paths.
- **M151 CORS Tier 3:** cors-fetch gate 26/26 BiDi + 25/25 CDP,
  XHR gate 18/18 both (verified in phase 1). The audit's network
  checks must reflect Tier 3 (no-cors opaque + XHR cross-origin
  over real CORS); the audit's own evaluate/keep-alive/page.content
  repros must still pass at their §11 counts.

**Expected numbers (parent-verified M151 baseline):** CDP methods
**84 / 15 domains** (82 + M146 `Fetch.continueWithAuth` + M148
`Target.attachToBrowserTarget`); BiDi arms **39** (unchanged);
jscompat 78/0/0 both drivers; regressions 179/179.

## §3. Deliverables (in order)

### 3.1 Re-run the audit scripts — new log dir `~/workspace/autocompat3-logs-v/`
The §11 scripts, same repros: per-origin evaluate matrix
(`autocompat-evaluate-origins.mjs`, expect 10/10 with the corrected
expectations — B/C2 hang is now a FAILURE, per §11.2), keep-alive
idle goto (both drivers), `page.content()` both drivers, worker
BiDi 6/6 + worker CDP 4/4, both-live 4/4, combined gate M122 13/13,
smoke 11×2 (reuse the existing probe scripts), the raw exception
asymmetry probe, and the M148 attach exercise (gate or equivalent
probe). If a run goes red, report it red with the log evidence; one
documented re-run with cause is allowed — never silently re-run to
green. Probe bugs (wrong binary path, wrong flags, wrong URL parse)
are NOT engine findings — fix the probe, say so, and move on
(§11.8 documents two of those from the last run).

### 3.2 Recount from dispatch code
CDP: count distinct `Domain.Method` strings in the `server.rs`
dispatch region, subtract events, report headline AND strict
numbers with the per-domain breakdown (same format as §11.7).
Expect headline **84** (strict 83). If the count differs, list
exactly which methods/events moved — do NOT force the count to
match. BiDi: recount arms from `dispatch.rs:87-230`, expect **39**
unchanged.

### 3.3 `docs/PUPPETEER_BIDI_RESULTS.md` + `docs/PLAYWRIGHT_CDP_RESULTS.md`
Headline + counts re-baselined to this run; the §11 numbers stay as
the baseline per line that changed.

### 3.4 `docs/AUTOMATION_COMPATIBILITY.md` — append §12 (do NOT touch §§1–11)
§12 records: environment, the audit matrix per driver, the
three-finding re-verification, the CDP/BiDi recounts, the M148
attach exercise, the exception asymmetry re-confirmation, smoke
table, DEFERRED count (expect 0), and a "§12.9 — Parent
verification" section left EMPTY for the parent.

## §4. Known findings / watch items (report, do NOT fix, do NOT dodge)

- **M146 open watch items:** the auth race in `veyra both` mode and
  the M123 retry guard remain open (parent-side). M148 closed the
  `Target.attachToBrowserTarget` item — record that it is now built
  and exercised here, do not re-open it.
- **M151 open follow-ups** (`Response.redirected`,
  `Response.clone()`, XHR `setRequestHeader` forbidden names; M144
  §5.3 citation untraceable): no gates exist — do NOT test them
  here, just do not claim them.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §5. Execution rules

- Log dir: `~/workspace/autocompat3-logs-v/` (NEW).
- Build FIRST: `export PATH="$HOME/.cargo/bin:$PATH" && cd ~/workspace/veyra &&
  cargo build --offline` (debug + release, the BINARY — gate scripts do
  not rebuild). Run suites SEQUENTIALLY; never start a second cargo run
  beside a live one. Every `muse.exec` is a fresh shell: prefix the PATH
  export + `cd` in the SAME command as every cargo invocation.
- Before any binary swap, `pgrep -x veyra` and kill stragglers by PID
  first (M150 lesson: an orphan `veyra devtools` server causes
  `ETXTBSY` on the next `cp`). Never `pkill -f`.
- Keep verification logs OUT of /tmp. No engine changes. No mocks.
  No edits to existing regression scripts except copying them to the
  new log dir. New test scripts only.
- During long verification, check the run logs directly on a timer —
  do NOT trust a background reminder to survive a restart (M146
  lesson).
- Brevity guard: all long output goes to log files; the report-back to
  the parent is ONE concise message (what shipped, files, measured
  numbers only, no pasted logs).

## §6. Report-back (one message)

Shipped files (with sizes), per-driver headline (x/22), the
three-finding re-verification (each with its repro result),
CDP/BiDi recounts (headline + strict, per-domain delta),
M148 attach exercise result, exception asymmetry re-confirmation,
smoke table summary (x/22), DEFERRED count, any FAIL/BLOCKED/new
finding with its log path. No log paste. No claim beyond what ran.
