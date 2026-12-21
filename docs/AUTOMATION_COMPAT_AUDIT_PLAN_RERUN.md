# AUTOMATION COMPAT AUDIT PLAN — RE-RUN (after the M123–M146 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by El (2026-11-28 19:10 WIB) after M146 DONE &
parent-verified. This is testing #2 of 3 in the re-run (same scope as
the 2026-11-22 run, re-baselined to the current state). Testing #1
(capability-aware) is DONE & parent-verified (matrix 169, VERIFIED 40).
Testing #3 (JS standard compat) runs AFTER this one — do NOT start it here.

## §0. Binding rules (unchanged)

El's spec (2026-11-22 02:33) still binds: audit-first; no mocks; no
engine changes to pass tests; no changing/deleting existing regression
tests without a clear technical reason; DEFERRED is neither PASS nor
FAIL and never fails CI; VERIFIED only from tests that passed. Full
spec: `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/automation-compat-audit-spec-2026-11-22.md`.
Run-2 plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN.md`. Run-2 results:
`docs/AUTOMATION_COMPATIBILITY.md` (+ §10 parent verification),
`docs/PUPPETEER_BIDI_RESULTS.md`, `docs/PLAYWRIGHT_CDP_RESULTS.md`.
Run-2 logs: `~/workspace/autocompat-logs-v/`.

## §1. Run-2 baseline (2026-11-22, parent-verified)

- **Verdict YELLOW / YELLOW**: BiDi 21/22 checks, CDP 21/22 checks;
  gate fresh M122 combined 13/13, M120 worker BiDi 6/6, worker CDP 4/4,
  both-live 4/4; smoke **22/22** (`firstFailure: null` in all 22 rows).
- **Three findings (all forwarded to the Veyra parent, all addressed
  by the M123–M146 arc — re-verify each with the SAME repro, never
  assume from the milestone having shipped):**
  1. Evaluate HANG on pre-existing tabs (CDP PARTIAL) — Playwright
     missed `frameNavigated`/`executionContextCreated` for tabs
     predating its connection; no event replay on attach. Fixed by
     **M130** (evaluate hang). Re-run the per-origin matrix
     (A/B/C1/C2/D/E) — especially **B** (blank pre-existing tab,
     hung 20.004 ms) and **C2** (BiDi-navigated tab, Playwright
     connects AFTER navigation, hung 20.001 ms), plus **C1**
     (connect BEFORE navigation, passed 57 ms).
  2. Stale keep-alive pool reuse — first navigation to the same host
     after 25 s idle failed deterministically with `SendRequest`
     (7/7, parent re-run 7/7 both paths); root cause
     `crates/veyra-net/src/client.rs:547` (hyper-util legacy client,
     no `pool_idle_timeout`, no retry on send). Fixed by **M123**.
     Re-run `autocompat-stale-keepalive.mjs` as-is (7/7 both paths).
  3. `page.content()` FAILED both paths — BiDi threw bare `Uncaught`,
     CDP returned the literal string `"undefined"`; root cause
     `XMLSerializer` absent + `outerHTML` unbound (engine
     `outer_html()` exists). Fixed by **M129**. Re-run the same
     `page.content()` checks on both paths.
- **BiDi exceptionDetails carry no message BY DESIGN**
  (`dispatch.rs:1251-1273`, `let _ = &err.message;`) — **M131 fixed
  line/column only, NOT the message**. Do NOT claim BiDi exception
  messages exist; re-confirm the asymmetry still holds.
- Wikipedia probe: separate from smoke; baseline NOT changed
  (~109k = `innerText`, ~146k = `textContent`).

## §2. What changed since run 2 — the M123–M146 delta (audit these)

- **CDP methods 81 → 82** — new `Fetch.continueWithAuth` (M146,
  CDP server only). **Count from the dispatch code, not from claims:**
  count distinct `Domain.Method` strings in
  `crates/veyra-devtools/src/server.rs` minus event names, the same
  way run 2 did (94 strings − 13 events = 81). Report the per-domain
  breakdown and the new total; do NOT copy 82 from this plan.
- **Regressions 173 → 174** — new gate `playwright-network-auth.mjs`
  (8/8, M146). The gate lives in the regression glob now.
- **jscompat 78/0/0** both drivers (M146 baseline).
- **M141 worker-listing flake** (starvation-by-silence proven; BiDi
  events forwarded only as a side effect of command processing) —
  re-run the worker-listing shape if the audit's scripts touch it;
  do NOT re-diagnose it.
- **M146 open watch items** (parent-side, do NOT fix): auth race in
  `veyra both` mode, `Target.attachToBrowserTarget`, M123 retry guard,
  interception-override end-to-end gate. Record whether the audit
  touches them.
- **M122 combined server** (`veyra both`): re-run the fresh combined
  gate (13/13 at run 2) + both-live (4/4).

## §3. Deliverables (in order)

### 3.1 Re-run the audit scripts — new log dir `~/workspace/autocompat2-logs-v/`
Reuse the run-2 scripts as-is (they live in
`crates/veyra-bidi/tests/client/autocompat-{bidi-path,evaluate-origins,both-live,stale-keepalive}.mjs`
and `crates/veyra-devtools/tests/client/autocompat-cdp-path.mjs`):
per-origin evaluate matrix, stale keep-alive (7/7 both paths),
`page.content()` both paths, `veyra both` live checks, worker gates
(BiDi 6/6, CDP 4/4), fresh M122 combined gate (13/13). Re-run the
smoke 11 sites × 2 drivers (same sites, same probe scripts as run 2).
If a script is broken by a real API change, fix the SCRIPT (with a
note), never the engine. If a run goes red, report it red with the
log evidence; one documented re-run with cause is allowed — never
silently re-run to green. The Wikipedia probe's 10 s gate failed on
live-network slowness in run 2 — if it fails again, do the 30 s
confirmation run and classify it the same way; do NOT re-baseline.

### 3.2 Recount CDP methods from dispatch code (§2)
Report the new total + per-domain breakdown in the compat doc. Same
for BiDi command arms (run 2: 39 arms) — recount from the BiDi
dispatch and report any change.

### 3.3 Update the three docs (do NOT rewrite run-2 history)
- `docs/AUTOMATION_COMPATIBILITY.md` — append a new section (§11,
  run 3) with the re-run verdicts, the per-origin matrix, the
  keep-alive re-run, the `page.content()` re-run, the CDP/BiDi
  recounts, the smoke table, and a "§11.9 — Parent verification"
  section left EMPTY for the parent. §§1–10 stay untouched.
- `docs/PUPPETEER_BIDI_RESULTS.md` and
  `docs/PLAYWRIGHT_CDP_RESULTS.md` — update the headline counts and
  the per-check tables to this run; keep the run-2 numbers visible
  as the previous baseline (a "run 2 → run 3" line per table).

### 3.4 Findings
Any FAIL is a finding with its repro + log path, forwarded to the
parent in the report-back (the parent sends it to the Veyra chat).
A previously-failing check that now passes is a CLOSED finding —
name it as closed, with its log. Do NOT silently drop a run-2
finding from the doc; each of the three gets an explicit
OPEN / CLOSED verdict in §11.

## §4. Watch items (report, do NOT fix, do NOT dodge)

- **M146 verification stall (2026-11-28/29):** a background reminder
  died with a VM restart and follow-up suites sat unrun ~8 h. Check
  the run logs directly on a timer during long runs and report
  position without waiting for a handoff.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**
- No engine changes. No mocks. No edits to existing regression
  scripts except copying them to the new log dir. New scripts only
  if a run-2 script is genuinely broken.

## §5. Execution rules

- Log dir: `~/workspace/autocompat2-logs-v/` (NEW). Machine free at
  start — verify with `pgrep -x cargo` / `pgrep -x rustc` first.
- Build FIRST: `export PATH="$HOME/.cargo/bin:$PATH" && cd ~/workspace/veyra &&
  cargo build --offline` (debug + release, the BINARY — gate scripts do
  not rebuild). Run suites SEQUENTIALLY; never start a second cargo run
  beside a live one. Every `muse.exec` is a fresh shell: prefix the PATH
  export + `cd` in the SAME command as every cargo invocation.
- Keep verification logs OUT of /tmp. One runtime restart already hit
  testing #1's regressions driver this morning — if a restart kills a
  driver mid-run, re-run it whole (idempotent logs) and record it.
- Brevity guard: all long output goes to log files; the report-back to
  the parent is ONE concise message (what shipped, files, measured
  numbers only, no pasted logs).

## §6. Report-back (one message)

Shipped files (with sizes), BiDi x/22 and CDP x/22 counts, smoke
x/22, the per-origin matrix results, keep-alive re-run (x/7 both
paths), `page.content()` re-run (both paths), the CDP/BiDi recounts
(new totals + per-domain breakdown), the three run-2 findings each
OPEN or CLOSED with its log, any new finding with repro + log path.
No log paste. No claim beyond what ran.
