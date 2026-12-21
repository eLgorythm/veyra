# JAVASCRIPT STANDARD COMPATIBILITY PLAN — RE-RUN 4, PHASE 3 (after the M147–M151 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by El (2026-11-29, after M151 DONE & verified).
This is testing #3 of 3 in the re-run (phase 1 capability-aware DONE &
verified 2026-11-30 ~08:45 WIB: matrix 176 features, VERIFIED 47;
phase 2 automation audit DONE & verified 2026-11-30 ~08:56 WIB:
BiDi 22/22, CDP 22/22, CDP 84 methods). This is the LAST phase.

## §0. Binding rules (unchanged since run 1)

El's spec (2026-11-21 10:40) still binds: audit first from source; test
only what exists; not-implemented is NOT a failure; NO mocks; NO claiming
support from API/structure alone; NO engine changes to pass tests; NO
changing or deleting existing regression tests without a clear technical
reason; all results reproducible; VERIFIED only from relevant tests that
passed — NEVER from source existing; DEFERRED is neither PASS nor FAIL
and never fails CI. Full rules:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/test-capability-audit-2026-11-21.md`.
Run 2 plan: `docs/JAVASCRIPT_COMPAT_PLAN.md`.
Re-run plan (2026-11-29): `docs/JAVASCRIPT_COMPAT_PLAN_RERUN.md`.
Spec: `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/javascript-compat-spec-2026-11-22.md`.

## §1. Baseline — the 2026-11-29 re-run (run 3)

- **BiDi 78 passed / 0 FAIL / 0 DEFERRED, CDP 78/0/0** (run 2:
  68/4/8); cross-path `veyra both` **6/6**; all seven areas GREEN
  (run 2: 3 GREEN + 4 YELLOW); overall **GREEN**. Log dir:
  `~/workspace/jscompat2-logs-v/`.
- **All five run-2 findings CLOSED:** F1 `window.onerror` (M128),
  F2 click-to-focus (M126 — the keyboard check now types after the
  click on both drivers), F3 `URL.href` fragment (M124), F4
  `location.href` setter (M125), G2 awaitPromise 0 ms after `goto`
  (M127 — probed FIRST at 0 ms, 2× exit 0, polling order
  `sync,promise,queue,timeout`; the 300 ms workaround REMOVED from
  `jscompat-both.mjs`; cross-path 6/6 at 0 ms).
- **DEFERRED 0** — all eight run-2 deferred items pass (classList
  M132, outerHTML + XMLSerializer M129, firstElementChild M133,
  import.meta.resolve M135, import maps M136, cross-origin modules
  M137, navigator.userAgent/platform M134).
- **Notes (re-confirm, do not re-open):** N1 `location.pathname`
  stale only when read in the SAME evaluate as pushState (diag3:
  same-evaluate `/` vs later `/pushed3`); N2 history traversal
  restores a fresh realm (evalMarker `<wiped>`, `popstate:/`);
  N3 BiDi exceptionDetails carries no message (re-confirmed in
  phase 2 of this re-run via a fresh raw probe — BiDi no message,
  CDP message, columnNumber 6 both); N4 moot (M129).
- **Count reconciliation (run 3, 80 → 78):** the (C) "absent
  evidence" PASS row + 4 deferred entries collapsed into 1 combined
  PASS check (−4); the (F) "navigator: maxTouchPoints only" PASS row
  merged into the userAgent+platform PASS check (−1); the (F) fetch
  cross-origin row split into two CORS checks (+1); 2 new checks
  added (userAgentData, outerHTML setter; +2). The §I table has 89
  rows vs 78 checks — fully accounted for in the run-3 parent
  verification (6 cross-path rows live in `jscompat-both.log`, the
  4 C rows share 1 combined check, the 3 navigator rows share 2
  checks). Any count change in THIS run needs the same explicit
  reconciliation.

## §2. What changed since the run-3 baseline — the M147–M151 delta

- **M151 CORS Tier 3** (the headline for this suite): `fetch()`
  mode `no-cors` → opaque + XHR cross-origin over real CORS
  (gates 26/26 BiDi + 25/25 CDP and 18/18 both, verified in phase 1).
  The suite's (F) section currently has fetch same-origin + fetch
  CORS allow + fetch CORS reject — **ADD two no-cors checks** to the
  (F) section of BOTH path scripts: (a) no-cors cross-origin
  resolves opaque (type `"opaque"`, status 0, empty headers, null
  body), (b) no-cors same-origin resolves `basic` with body +
  headers intact. Reconcile the headline count explicitly
  (78 → **80** if both are added, or document why not added — do
  NOT silently change the count). The XHR rows already pass; verify
  they still pass, do not rewrite them.
- **M147 `navigator.clipboard` + `HTMLMediaElement`:** JS-visible
  APIs VERIFIED in phase 1 — the suite needs no new rows for them
  (they are not in §I); do NOT add rows for engine features the
  suite does not cover.
- **M147 `@supports` / windows-1252 / `Emulation.setTimezoneOverride`:**
  CSS / decoding / CDP — not JS-compat rows. No action.
- **M148 `Target.attachToBrowserTarget`:** CDP-surface, no JS
  impact. No action (exercised in phase 2, 9/9).
- **M149 Puppeteer pin 25.19.0:** the BiDi client the suite runs
  on. Confirm no BiDi breakage; if a BiDi check fails in a way
  that smells like a client-version difference, say so with the
  log — do NOT work around it by pinning back.
- **M150 raw-WS retirement:** gate simplification, no engine
  change. No action for this suite.

**Expected numbers:** BiDi **80/0/0** (78 + 2 new no-cors checks),
CDP **80/0/0**, cross-path **6/6**, DEFERRED 0, all seven areas
GREEN — or 78/0/0 with a documented reason the no-cors checks were
not added. Either way the count must reconcile on the record.

## §3. Deliverables (in order)

### 3.1 Re-run the suite — new log dir `~/workspace/jscompat3-logs-v/`
`jscompat-bidi.mjs`, `jscompat-cdp.mjs`, `jscompat-both.mjs` (with
the two no-cors checks added to the (F) section of the path scripts,
documented in the scripts), the G2 diag probes at 0 ms (run TWICE,
as in run 3), and diag3 (N1/N2 re-confirmation). If a run goes red,
report it red with the log evidence; one documented re-run with cause
is allowed — never silently re-run to green. The G2 evidence stays
the diag probes, not a numbered main-script check (as in runs 2–3).

### 3.2 `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` — re-baseline, do NOT rewrite history
Headline + §J re-baselined to this run; the run-3 numbers stay as
the baseline per row that changed; the count reconciliation
(§1, 78 → 80 or 78 → 78) written out in full; the "Parent
verification (testing side, re-run 4)" section at the end left
EMPTY for the parent.

## §4. Known findings / watch items (report, do NOT fix, do NOT dodge)

- **M151 open follow-ups** (`Response.redirected`,
  `Response.clone()`, XHR `setRequestHeader` forbidden names; M144
  §5.3 citation untraceable): no gates exist — do NOT test them
  here, just do not claim them.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §5. Execution rules

- Log dir: `~/workspace/jscompat3-logs-v/` (NEW).
- Build FIRST: `export PATH="$HOME/.cargo/bin:$PATH" && cd ~/workspace/veyra &&
  cargo build --offline` (debug + release, the BINARY — gate scripts do
  not rebuild). Run suites SEQUENTIALLY; never start a second cargo run
  beside a live one. Every `muse.exec` is a fresh shell: prefix the PATH
  export + `cd` in the SAME command as every cargo invocation.
- Before any binary swap, `pgrep -x veyra` and kill stragglers by PID
  first (M150 lesson). Never `pkill -f`.
- Keep verification logs OUT of /tmp. No engine changes. No mocks.
  New test scripts only; the two no-cors checks are the only script
  change, documented in the scripts.
- During long verification, check the run logs directly on a timer —
  do NOT trust a background reminder to survive a restart (M146
  lesson).
- Brevity guard: all long output goes to log files; the report-back to
  the parent is ONE concise message (what shipped, files, measured
  numbers only, no pasted logs).

## §6. Report-back (one message)

Shipped files (with sizes), per-path headline (x/0/0), cross-path
(x/6), the count reconciliation (78 → x, each delta named), the
G2 0 ms probes (2×), diag3 N1/N2 values vs run 3, DEFERRED count,
any FAIL/BLOCKED/new finding with its log path. No log paste. No
claim beyond what ran.
