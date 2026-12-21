# AUTOMATION COMPAT AUDIT PLAN — RE-RUN 4 (after the M154–M160 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by the Veyra parent (2026-12-02 ~22:09 WIB, after
M160 DONE & verified). This is testing #2 of 3 in re-run 6 (same scope
as the 2026-11-22, 2026-11-29, 2026-11-30 and 2026-11-30 runs,
re-baselined to the current state). Testing #1 (capability-aware
re-run) is DONE & verified (matrix 187 / VERIFIED 57, all suites
matching the M160 baseline). Testing #3 (JS standard compat) runs
AFTER this one, with its own plan — do NOT start it here.

## §0. Binding rules (unchanged since run 1)

El's spec (2026-11-21 10:40) still binds: audit first from source; test
only what exists; not-implemented is NOT a failure; NO mocks; NO claiming
support from API/structure alone; NO engine changes to pass tests; NO
changing or deleting existing regression tests without a clear technical
reason; all results reproducible; VERIFIED only from relevant tests that
passed. Full rules:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/test-capability-audit-2026-11-21.md`.
Run-5 plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN3.md`.
Run-5 log dir: `~/workspace/autocompat4-logs-v/`.

## §1. Run-5 baseline (2026-11-30 ~18:30 WIB, parent-verified)

- **Both paths GREEN: BiDi 22/22, CDP 22/22**
  (`{"ok":true,"passed":22,"failed":[]}` in both path logs); smoke
  22/22 (`firstFailure: null` 11+11); combined gate M122 **13/13**;
  worker BiDi 6/6, worker CDP 4/4; both-live 4/4; M148 attach
  **9/9**. DEFERRED 0.
- **Run-2 findings stay CLOSED:** F1 evaluate matrix 10/10 (A 47 ms,
  B 42 ms, C1 42 ms, C2 51 ms, D/E ok); F2 keep-alive — the script
  exits 1 with 5/7, the two "failures" being `goto unexpectedly
  succeeded` (exit-1 IS the proof); F3 `page.content()` PASS in
  both path logs' **`.err` files** (the PASS lines live in stderr,
  not stdout — the run-4 doc misquoted this; run 5 fixed it).
- **CDP: 91 methods / 16 domains** (corrected twice during run 5:
  92, then 94, then 91 — 106 dispatch strings in
  `server.rs:2241-6292` minus **15 real events**: Page 5
  (domContentEventFired, frameNavigated, lifecycleEvent,
  loadEventFired, navigatedWithinDocument), Target 5
  (attachedToTarget, detachedFromTarget, targetCreated,
  targetDestroyed, targetInfoChanged), Runtime 2
  (executionContextCreated/Destroyed), Fetch 2 (requestPaused,
  authRequired), DOM 1 (setChildNodes)). Per-domain methods:
  Accessibility 8, Page 16, Target 12, DOM 9, Runtime 7, Network
  6, Emulation 6, Fetch 6, Input 4, Browser 4, Storage 3, Audits
  2, Inspector 2, Log 2, Performance 2, WebMCP 2. **BiDi 39 arms**
  (session 5, browser 4, browsingContext 9, network 9, script 7,
  input 2, storage 3). The `browsingContext.foo` string at
  `dispatch.rs:5539` is a M53 unit-test fixture, NOT an arm;
  `network.setCacheDisabled` is a comment/test-list entry, NOT
  an arm.
- **Ax gate 44/44 + ariaSnapshot cross-check 6/6** (same fixture,
  heading/button/link/textbox/checkbox/img, `"agree":true`).
  Unknown method `Accessibility.noSuchMethod` → `{"code":-32601,
  "message":"Method not found"}`, `gotExpectedError:true`.
- **Exception asymmetry (re-confirmed, documented limitation, NOT
  a finding):** BiDi `{"columnNumber":6,"exception":{"type":"error"},
  "lineNumber":0,"text":"Uncaught","url":"about:blank"}` (no
  message); CDP `{"columnNumber":6,"description":"Error: hello-msg
  (<devtools>:1:7)...","text":"Uncaught"}`. M131 fixed line/column
  only.
- **Smoke / Wikipedia:** Wikipedia CDP goto 13.373 ms / innerText
  109.583, BiDi 8.575 ms / 109.564 — baseline NOT changed
  (~109k = `innerText`, ~146k = `textContent`). The trailing
  `{"kind":"api-checklist",...}` line in `smoke-bidi.log` is a
  checklist note, not a 12th site.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §2. What changed since run 5 — the M154–M160 delta (audit these)

M154 table/label IDL (gate 30/30 CDP + 27/27 BiDi), M155
`userContext` on BiDi payloads (gate 12/12 raw WS), M156
nested-table parser fix (gate 6/6 both), M157 table/label
mutation methods (gate 26/26 + 25/25), M158 live
HTMLCollection/NodeList (gate 20/20 + 19/19), M159
meter/progress/output value IDL (gate 12/12 both), M160
`location.pathname` sync after `pushState` (gate 10/10 both).
All seven gates were re-proved in phase 1 of this re-run
(testcap6-logs-v) at their milestone counts — do NOT re-prove
them as regression gates here; this phase audits the
automation surface.

- **Recount CDP from dispatch code: expected 91 methods / 16
  domains.** M154–M160 added NO protocol methods (all
  engine/IDL work), so the count should be unchanged — but
  recount it the same way the parent did in run 5 (region
  `server.rs`, distinct `Domain.Method` strings minus the 15
  real events listed in §1) and report the per-domain
  breakdown; the delta vs run 5 must be zero in every domain.
  If the count comes out differently, say so with the strings —
  do NOT force it to 91.
- **BiDi arms: expected unchanged at 39.** Count them the same
  way as run 5 and report any change — do NOT assume none.
- **Re-run the ax gate** (`playwright-ax-tree.mjs`) from this
  run's log dir and record 44/44 from this run's log (do NOT
  cite the M153 gate log or the phase-1 log as this phase's
  evidence).
- **Re-run the userContext gate** (`puppeteer-user-context.mjs`,
  BiDi, raw WebSocket) from this run's log dir and record 12/12
  from this run's log — it is a BiDi-surface gate and this phase
  owns the automation surface.
- **Cross-check `page.ariaSnapshot()` vs the CDP tree:** the
  M154 fix CLOSED the two M153 §5.2 gaps (the `<th>` distiller
  crash and the missing label IDL), so the run-5 fixture
  restriction is LIFTED — this time INCLUDE a `<th>` element
  and a labelled textbox in the cross-check fixture and report
  whether the distiller handles them (the M154 gate's oracle
  checks 28–30 pass on the new binary and fail on the old one
  with the pinned `TypeError`). A distiller crash now would be
  a finding (it contradicts the M154 gate); agreement is a
  one-line confirmation, not a new gate.
- **Unknown-method behaviour:** re-confirm from this run that
  calling an Accessibility method name that does not exist
  still errors (one probe is enough, `-32601`).

## §3. Deliverables (in order)

### 3.1 Re-run the audit — new log dir `~/workspace/autocompat5-logs-v/`
- Both path scripts (BiDi 22, CDP 22) + smoke 11×2 + combined
  gate M122 13/13 + worker gates (BiDi 6/6, CDP 4/4) + both-live
  4/4 + M148 attach gate 9/9 + the per-origin evaluate matrix
  (10/10) + the stale-keep-alive script (exit 1 with 5/7 IS the
  proof of closed — see run 3 §11.3) + the exception-asymmetry
  probe (fresh, both paths) + the ax gate 44/44 + the
  userContext gate 12/12 + the ariaSnapshot-vs-tree cross-check
  (§2, now WITH `<th>` + labelled textbox).
- If a run goes red, report it red with the log evidence; one
  documented re-run with cause is allowed — never silently re-run
  to green.

### 3.2 `docs/PUPPETEER_BIDI_RESULTS.md` + `docs/PLAYWRIGHT_CDP_RESULTS.md`
Re-baseline to run 6 (run-5 numbers kept as baseline wherever a
row changed). The CDP doc keeps the 91/16 count with the
15-event note; the BiDi doc records the userContext gate in its
fresh-gates table.

### 3.3 `docs/AUTOMATION_COMPATIBILITY.md` — append §14 (do NOT touch §§1–13)
§14 records: headline (BiDi x/22, CDP x/22), smoke table, the
three run-2 findings re-proved, the CDP recount (91/16
expected, per-domain breakdown, the 15 events named), BiDi arms
(39 expected), the ax gate + userContext gate + ariaSnapshot
cross-check (with `<th>`), the exception asymmetry
re-confirmation, DEFERRED count, and a "§14.9 — Parent
verification" section left EMPTY for the parent.

## §4. Known findings / watch items (report, do NOT fix, do NOT dodge)

- **The two M153 §5.2 gaps are CLOSED by M154** (record as
  context, not as audit findings): the `<th>` ariaSnapshot
  crash and the missing label IDL. The cross-check fixture
  restriction from run 5 is lifted (§2).
- **M146/M148 open watch items:** the auth race in `veyra both`
  mode and the M123 retry guard remain open (parent-side). Do not
  re-open `Target.attachToBrowserTarget` (closed by M148,
  exercised 9/9 in run 5 and again here).
- **Wikipedia gate (from phase 1):** the 10 s `load` gate
  failed ×3 in phase 1 (external slowness — the 30 s probe
  passed at 12,606 ms / 146,853 bodyChars, exactly the M160
  baseline). The smoke Wikipedia rows (which wait for
  `domcontentloaded`) pass on both drivers. If a smoke wiki
  goto is slow, report the ms — do NOT treat it as an engine
  failure, and do NOT change the baseline.
- **TND note:** the M153 eval's TND figure 103/52 is WRONG —
  the failed-sum is 103/47 (verified from the m152, m153,
  run-5 and run-6 logs). Do not quote 103/52 anywhere in this
  phase's docs.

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
  No edits to existing audit/regression scripts except copying
  them to the new log dir. New probe scripts only (the
  exception-asymmetry probe + the ariaSnapshot cross-check).
- During long verification, check the run logs directly on a timer
  — do NOT trust a background reminder to survive a restart (M146
  lesson).
- Brevity guard: all long output goes to log files; the report-back
  to the parent is ONE concise message (what shipped, files,
  measured numbers only, no pasted logs).

## §6. Report-back (one message)

Shipped files (with sizes), BiDi x/22 + CDP x/22, smoke x/22,
combined gate 13/13, worker gates, both-live 4/4, M148 attach 9/9,
evaluate matrix 10/10, keep-alive script exit + its two
"unexpectedly succeeded" lines, `page.content()` PASS in both path
logs (note whether it was in `.log` or `.err`), the CDP recount
(methods/domains + per-domain delta vs run 5, the 15 events
named), BiDi arms, ax gate 44/44 + userContext gate 12/12 from
this run's logs, ariaSnapshot-vs-tree result (including the
`<th>` + labelled-textbox outcome), exception asymmetry verbatim
from the fresh probe, DEFERRED count, any FAIL/BLOCKED/
regression finding with its log path. No log paste. No claim beyond
what ran.
