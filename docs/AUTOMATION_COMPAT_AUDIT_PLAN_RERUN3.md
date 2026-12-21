# AUTOMATION COMPAT AUDIT PLAN — RE-RUN 3 (after the M152–M153 arc)

Parent-audited plan for the builder. Read it in full first; it is the spec.
Status: re-run ordered by El (2026-11-30 17:28 WIB, after M153 DONE &
verified). This is testing #2 of 3 in re-run 5 (same scope as the
2026-11-22, 2026-11-29 and 2026-11-30 runs, re-baselined to the current
state). Testing #1 (capability-aware re-run) is DONE & verified
(matrix 181 / VERIFIED 50, all suites matching the M153 baseline).
Testing #3 (JS standard compat) runs AFTER this one, with its own
plan — do NOT start it here.

## §0. Binding rules (unchanged since run 1)

El's spec (2026-11-21 10:40) still binds: audit first from source; test
only what exists; not-implemented is NOT a failure; NO mocks; NO claiming
support from API/structure alone; NO engine changes to pass tests; NO
changing or deleting existing regression tests without a clear technical
reason; all results reproducible; VERIFIED only from relevant tests that
passed. Full rules:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/test-capability-audit-2026-11-21.md`.
Run-4 plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN2.md`.
Run-4 log dir: `~/workspace/autocompat3-logs-v/`.

## §1. Run-4 baseline (2026-11-30 ~08:56 WIB, parent-verified)

- **Both paths GREEN: BiDi 22/22, CDP 22/22**
  (`{"ok":true,"passed":22,"failed":[]}` in both path logs); smoke
  22/22 (`firstFailure: null` 11+11); combined gate M122 **13/13**;
  worker BiDi 6/6, worker CDP 4/4; both-live 4/4. DEFERRED 0.
- **Run-2 findings stay CLOSED:** F1 evaluate matrix 10/10 (A 42 ms,
  B 44 ms, C1 42 ms, C2 45 ms, D/E ok); F2 keep-alive — the script
  exits 1 with 5/7, the two "failures" being `goto unexpectedly
  succeeded` (exit-1 IS the proof); F3 `page.content()` PASS in both
  path logs.
- **Recount CDP (parent, from code): 84 methods / 15 domains**
  (strict 83 — `DOM.setChildNodes` is an event); per-domain methods:
  Page 16, Target 12, DOM 10, Runtime 7, Network 6, Emulation 6,
  Fetch 6, Input 4, Browser 4, Storage 3, Audits 2, Inspector 2,
  Log 2, Performance 2, WebMCP 2. **BiDi 39 arms** (session 5,
  browser 4, browsingContext 9, network 9, script 7, input 2,
  storage 3). The `browsingContext.foo` string at
  `dispatch.rs:5539` is a M53 unit-test fixture, NOT an arm.
- **M148 attach:** gate 9/9 — the M146 watch item is CLOSED.
- **Exception asymmetry (re-confirmed, documented limitation, NOT
  a finding):** BiDi `{"columnNumber":6,"exception":{"type":"error"},
  "lineNumber":0,"text":"Uncaught","url":"about:blank"}` (no
  message); CDP `{"columnNumber":6,"description":"Error: hello-msg
  (<devtools>:1:7)...","text":"Uncaught"}`. M131 fixed line/column
  only.
- **Smoke / Wikipedia:** Wikipedia CDP goto 11.001 ms / innerText
  109.583, BiDi 10.954 ms / 109.564 — baseline NOT changed
  (~109k = `innerText`, ~146k = `textContent`). The trailing
  `{"kind":"api-checklist",...}` line in `smoke-bidi.log` is a
  checklist note, not a 12th site.
- **FORBIDDEN to probe: Shopee / Tokopedia / TikTok / banks.**

## §2. What changed since run 4 — the M152–M153 delta (audit these)

**M152 CORS 3 follow-up** (eval:
`docs/CORS3_FOLLOWUP_EVALUATION.md`): `Response.redirected`,
`Response.clone()`, XHR `setRequestHeader` forbidden rejection,
M144 §5.3 CLOSED as a non-gap (no code, pinned by cors-fetch gate
check 32/31). Cors-fetch gate is now **32/32 BiDi + 31/31 CDP**;
XHR 92 assertions both, ALL OK. The audit's own scripts do not
need new checks for these — re-run the cors-fetch gate as part of
the regression set and record the tallies; the capability re-run
already verified them (phase 1 §13.6).

**M153 Accessibility tree** (eval:
`docs/ACCESSIBILITY_TREE_EVALUATION.md`). A real accessibility
tree, Tier 1 (no geometry, no events), built from the DOM plus
computed style, rebuilt statelessly on every call with deterministic
per-build `AXNodeId`s in document order. New CDP `Accessibility`
domain with **8 methods** — `enable`, `disable`,
`getPartialAXTree`, `getFullAXTree`, `getRootAXNode`,
`getAXNodeAndAncestors`, `getChildAXNodes`, `queryAXTree` —
dispatched from `server.rs:3449`. Gate `playwright-ax-tree.mjs`
(CDP-only): **44/44** (37 named checks). Negctl vs the preserved
M152 binary: 2/44.
- **Recount CDP from dispatch code: expected 92 methods / 16
  domains** (strict 91). Count the same way the parent did in
  run 4 (region `server.rs`, distinct `Domain.Method` strings
  minus the 14 events) and report the per-domain breakdown; the
  delta vs run 4 must be exactly the 8 Accessibility methods.
  If the count comes out differently, say so with the strings —
  do NOT force it to 92.
- **Re-run the ax gate** (`playwright-ax-tree.mjs`) from this
  run's log dir and record 44/44 from this run's log (do NOT
  cite the M153 gate log as this run's evidence).
- **Cross-check `page.ariaSnapshot()` vs the CDP tree:** M153
  notes `page.ariaSnapshot()` already worked before (in-page, not
  M153's work) and matches the tree. Probe both on the SAME
  fixture page (no `<th>` — see §4) and report whether they agree
  (role/name structure). A disagreement is a finding; agreement
  is a one-line confirmation, not a new gate.
- **BiDi arms: expected unchanged at 39.** Count them the same
  way as run 4 and report any change — do NOT assume none.
- **Unknown-method behaviour:** the M53 fixture asserts an
  unknown BiDi method errors, not succeeds. The 42 negctl
  failures on the M152 binary were `Method not found` (-32601).
  Re-confirm from this run that calling an Accessibility method
  name that does not exist still errors (one probe is enough).

## §3. Deliverables (in order)

### 3.1 Re-run the audit — new log dir `~/workspace/autocompat4-logs-v/`
- Both path scripts (BiDi 22, CDP 22) + smoke 11×2 + combined
  gate M122 13/13 + worker gates (BiDi 6/6, CDP 4/4) + both-live
  4/4 + M148 attach gate 9/9 + the per-origin evaluate matrix
  (10/10) + the stale-keep-alive script (exit 1 with 5/7 IS the
  proof of closed — see run 3 §11.3) + the exception-asymmetry
  probe (fresh, both paths) + the ax gate 44/44 + the
  ariaSnapshot-vs-tree cross-check (§2).
- If a run goes red, report it red with the log evidence; one
  documented re-run with cause is allowed — never silently re-run
  to green.

### 3.2 `docs/PUPPETEER_BIDI_RESULTS.md` + `docs/PLAYWRIGHT_CDP_RESULTS.md`
Re-baseline to run 5 (run-4 numbers kept as baseline wherever a
row changed). Add the ax gate to the fresh-gates table (CDP doc
only) and the Accessibility domain to the CDP method table (8
methods, 44/44 gate).

### 3.3 `docs/AUTOMATION_COMPATIBILITY.md` — append §13 (do NOT touch §§1–12)
§13 records: headline (BiDi x/22, CDP x/22), smoke table, the
three run-2 findings re-proved, the CDP recount (92/16 expected,
per-domain breakdown, strict count), BiDi arms (39 expected),
the ax gate + ariaSnapshot cross-check, the exception asymmetry
re-confirmation, DEFERRED count, and a "§13.9 — Parent
verification" section left EMPTY for the parent.

## §4. Known findings / watch items (report, do NOT fix, do NOT dodge)

- **Two old DOM gaps found during M153 gating (NOT to fix here):**
  (a) `<th>` crashes Playwright's `ariaSnapshot` distiller
  (table-structure IDL not yet present); (b) `input.labels` /
  `label.control` / `label.htmlFor` not implemented (the distiller
  shows a labelled textbox as unnamed; the CDP tree itself is
  unaffected). Do NOT build a fixture with `<th>` for the
  ariaSnapshot cross-check — it crashes the distiller, which is
  the known gap, not an audit failure. Record both gaps in §13
  as context, not as audit findings.
- **M146/M148 open watch items:** the auth race in `veyra both`
  mode and the M123 retry guard remain open (parent-side). Do not
  re-open `Target.attachToBrowserTarget` (closed by M148,
  exercised 9/9 in run 4 and again here).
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
logs, the CDP recount (methods/domains + strict count +
per-domain delta vs run 4), BiDi arms, ax gate 44/44 from this
run's log, ariaSnapshot-vs-tree result, exception asymmetry
verbatim from the fresh probe, DEFERRED count, any FAIL/BLOCKED/
regression finding with its log path. No log paste. No claim beyond
what ran.
