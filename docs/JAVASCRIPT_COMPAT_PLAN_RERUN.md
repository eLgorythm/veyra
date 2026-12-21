# JAVASCRIPT STANDARD COMPATIBILITY PLAN — RE-RUN (after the M123–M146 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by El (2026-11-28 19:10 WIB) after M146 DONE &
parent-verified. This is testing #3 of 3 in the re-run (same scope as
the 2026-11-22 run, re-baselined to the current state). Testing #1
(capability-aware) is DONE & parent-verified (matrix 169, VERIFIED 40).
Testing #2 (automation compat audit) is DONE & parent-verified (both
paths GREEN, 22/22 each, all three run-2 findings CLOSED). This is the
LAST testing — nothing follows it.

## §0. Binding rules (unchanged)

El's spec (2026-11-22 02:33) still binds: verify JS in VEYRA's runtime
(Boa) via both paths — NOT the Node client runtime; audit-first; test
only what exists; not-implemented = DEFERRED, never FAIL; NO mocks; NO
engine changes to pass tests; NO changing/deleting existing regression
tests without a clear technical reason; DEFERRED is neither PASS nor
FAIL and never fails CI; VERIFIED only from tests that passed. Full
spec: `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/javascript-compat-spec-2026-11-22.md`
(§A–J). Run-2 plan: `docs/JAVASCRIPT_COMPAT_PLAN.md`. Run-2 results:
`docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` (+ parent verification).
Run-2 logs: `~/workspace/jscompat-logs-v/`.

## §1. Run-2 baseline (2026-11-22, parent-verified)

- **Both paths IDENTICAL: 68 passed, 4 FAIL, 8 DEFERRED** per path;
  cross-path `veyra both` 6/6. Overall verdict **YELLOW**. Verdicts
  per area: Basic JS YELLOW, ECMAScript coverage GREEN, JS execution
  GREEN, DOM integration YELLOW, Async GREEN, Browser API YELLOW,
  Automation evaluation YELLOW.
- **The 4 FAILs + G2 (all forwarded to the Veyra parent, all
  addressed by M123–M131 — re-verify each with the SAME repro,
  never assume from the milestone having shipped):**
  F1 (A) `window.onerror` never called on script error — **M128**.
  F2 (D) mouse click does not move focus to the clicked input —
  **M126**. F3 (F) `URL.href` drops the fragment — **M124**.
  F4 (F) `location.href` has no setter — **M125**. G2 (G)
  awaitPromise evaluate right after `goto` throws "Execution
  context was destroyed" (0 ms fails, 300 ms passes) — **M127**.
  Each gets an explicit OPEN / CLOSED verdict in the doc.
- **The 8 DEFERRED (same both paths):** classList, outerHTML,
  XMLSerializer, firstElementChild, import.meta.resolve, import maps,
  cross-origin modules, navigator.userAgent/platform. **Six of
  these were built by M132–M137** (classList M132,
  firstElementChild M133, navigator.userAgent/platform M134,
  import.meta.resolve M135, import maps M136, cross-origin modules
  M137) — re-probe each from the live runtime; a DEFERRED item
  that now passes becomes a PASS (with its log), not a silent
  deletion. outerHTML + XMLSerializer were built by **M129**
  (`page.content()`) — re-probe both as well.
- **Behavior notes (not findings, re-confirm or update):** N1
  `location.pathname` stale only within the same evaluate as
  pushState; N2 history traversal restores a fresh realm (state
  wiped, popstate still fires); N3 BiDi exceptionDetails carry no
  message (M131 fixed line/column only — re-confirm the message
  asymmetry still holds, as testing #2 just did);
  N4 `diag-both6.log` was the builder's own test artifact.
- **The parent suite's headline (78/0/0 both drivers, M146
  baseline) is a DIFFERENT count** — it is the jscompat
  cross-check inside the milestone gates, not this testing's
  per-path table. Do NOT paste 78/0/0 into this doc's headline;
  this doc's headline is THIS run's per-path counts.

## §2. What changed since run 2 — the M123–M146 delta (audit these)

M123 keep-alive, M124 URL.href, M125 location.href setter, M126
click-to-focus, M127 G2 race, M128 window.onerror, M129 page.content
(outerHTML bound + XMLSerializer implemented), M130 evaluate hang,
M131 exceptionDetails line/column, M132 classList, M133
firstElementChild, M134 navigator.userAgent/platform, M135
import.meta.resolve, M136 import maps, M137 cross-origin modules,
M138–M144 CORS tiers + credentials channel (fetch/XHR/module
loader behavior may change §F rows — re-run them), M145 header
hygiene, M146 CDP auth stage (CDP-surface only — do NOT add engine
rows for it; the auth gate is testing #1/#2's territory, not this
doc's). Eval docs under `docs/*EVALUATION.md`; freshest driver
set: `~/workspace/m146-logs-v/`.

## §3. Deliverables (in order)

### 3.1 Re-run the jscompat scripts — new log dir `~/workspace/jscompat2-logs-v/`
Reuse the run-2 scripts as-is (`crates/veyra-bidi/tests/client/jscompat-bidi.mjs`,
`jscompat-both.mjs`, `crates/veyra-devtools/tests/client/jscompat-cdp.mjs`)
plus the fixtures in `tests/jscompat-fixtures/` (9 HTML + 4 support
files). Re-run the per-area checks (A–G) on BOTH paths and the
cross-path `veyra both` run. If a script is broken by a real API
change, fix the SCRIPT (with a note), never the engine. The G2
workaround in `jscompat-both.mjs` (settle 300 ms after goto) was for
the OLD race — re-probe the 0 ms case first; if M127 closed it, the
workaround comes OUT and the check runs at 0 ms (record which).
If a run goes red, report it red with the log evidence; one
documented re-run with cause is allowed — never silently re-run
to green. Fixture server stays loopback-local; no live-network
dependency, no idle gaps.

### 3.2 Re-baseline the doc — `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`
This doc's headline + §J are still the 2026-11-22 snapshot — that
is the point of this re-run. Update them to THIS run's results:
new headline table (per-path passed/failed/deferred + cross-path),
the §I feature table (flip rows that now pass, with the new log
cites; keep the run-2 rows visible as the previous baseline —
a "run 2 → run 3" note per changed row), the Findings section
(each of F1–F4 + G2 gets OPEN / CLOSED with its repro + log),
the DEFERRED list (whatever remains deferred, with reason +
evidence), the Notes (N1–N3 re-confirmed or updated), and §J
verdicts per area + overall. Append a parent-verification section
left EMPTY for the parent. Do NOT rewrite the run-2 history —
append/replace in place with the run-2 numbers kept visible.

### 3.3 Findings
Any FAIL is a finding with its repro + log path, forwarded to the
parent in the report-back (the parent sends it to the Veyra chat).
A previously-failing check that now passes is a CLOSED finding —
name it as closed, with its log. Do NOT silently drop a run-2
finding from the doc; each of F1–F4 + G2 gets an explicit
OPEN / CLOSED verdict.

## §4. Watch items (report, do NOT fix, do NOT dodge)

- **M146 verification stall (2026-11-28/29):** a background reminder
  died with a VM restart and follow-up suites sat unrun ~8 h. Check
  the run logs directly on a timer during long runs and report
  position without waiting for a handoff.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**
- No engine changes. No mocks. No edits to existing regression
  scripts except copying them to the new log dir. New diagnostic
  scripts only if genuinely needed (name them `jscompat2-diag*.mjs`,
  delete them or keep them only if the doc cites them).

## §5. Execution rules

- Log dir: `~/workspace/jscompat2-logs-v/` (NEW). Machine free at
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

Shipped files (with sizes), per-path headline (passed/failed/deferred
both paths + cross-path x/6), §J verdicts per area + overall, the
five run-2 findings each OPEN or CLOSED with its log, the remaining
DEFERRED list with counts, any new finding with repro + log path.
No log paste. No claim beyond what ran.
