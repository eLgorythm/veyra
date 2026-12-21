# M156 EVALUATION — Parser drops a `<tr>` after a nested-table cell

## §0. Status

- **Milestone:** M156. **Plan:** `docs/M156_PLAN.md`.
- **Source:** M154 §5.3 / §7.4 finding, parent-probe-confirmed
  (2026-11-30): a mid-table nested shape lost its following row.
- **Scope:** ONE file, `crates/veyra-html/src/tree_builder.rs`,
  plus two gate scripts and unit tests. No engine, no IDL, no
  protocol change.

## §1. What changed

In `fn in_table` (`crates/veyra-html/src/tree_builder.rs`), the
hard `self.mode = Mode::InBody` is replaced by
`self.reset_insertion_mode()` in BOTH arms:

- the `table` **end-tag** arm (:2150) — pop, clear formatting to
  marker, reset, token consumed (no reprocess);
- the `table` **start-tag** arm (:2103) — pop, clear formatting to
  marker, reset, THEN reprocess the token (the reprocess stays,
  and the reset happens BEFORE it).

Nothing else in the function changed: `pop_until(&["table"])`,
`clear_formatting_to_marker()`, the `has_in_scope` guards, and
foster parenting are all untouched. `reset_insertion_mode()`
(:937) is reused, not re-implemented — the two new call sites
join the five that already existed (`</template>`, `</select>`,
table-body/row end tags), for seven total.

## §2. Audit of every `Mode::InBody` assignment (§1.2)

Grep over `tree_builder.rs`, each site adjudicated against the
live WHATWG text (fetched 2026-12-01):

| Site | Context | Verdict |
|---|---|---|
| :442–443 | `TreeBuilder::new` defaults for `text_return` / `template_return` | Correct defaults, not mode assignments. Leave. |
| :929, :972 | `reset_insertion_mode()` fallback (empty stack / no match) | Correct. Leave. |
| :961–962 | `reset_insertion_mode()` maps `body` / `frameset` → `InBody` | Matches the reset algorithm. Leave. |
| :967 | `reset_insertion_mode()` sets `template_return = InBody` when the reset lands in `InTemplate` | Empty-template-stack fallback. Leave. |
| :1284 | `process()` dispatch arm | Not an assignment. |
| :1651 | after-head `body` start tag → `InBody` | Spec-literal. Leave. |
| :1660 | after-head `frameset` start tag → `InBody` | **THIRD VERDICT — real deviation, NOT fixed here.** Live text (§13.2.6.4.6 "after head"): "Insert an HTML element for the token. Switch the insertion mode to 'in frameset'." Veyra has NO `InFrameset` mode at all (0 occurrences in the file; the `Mode` enum has none) — implementing "in frameset" is a whole new insertion mode, out of M156's one-file table-fix scope. Recorded as a named follow-up (frameset support), not touched. |
| :1860 | `enter_template_mode(Mode::InBody)` for `<template>` | Return mode. Correct. Leave. |
| :1938/1942/1946 | `enter_text_mode(Mode::InBody)` for `xmp` / `iframe` / `noembed` / `noframes` / `textarea` / `script` / `style` / `title` | Body-level text elements return to `InBody`. Correct. Leave. |
| :2103 | `in_table` `table` **start-tag** arm | **THE FIX (start-tag half).** |
| :2150 | `in_table` `table` **end-tag** arm | **THE FIX (end-tag half).** |
| :2510, :2524 | `after_body` → `InBody` + reprocess | Spec-literal ("after body" anything-else). Leave. |
| :2597 | `parse_fragment` initial-mode fallback → `InBody` | Spec §13.4 default. Leave. |

Also confirmed correct (not `InBody` assignments, plan-named):
`in_cell` sets `InRow` after `</td>`/`</th>` and `in_caption`
sets `InTable` after `</caption>` — both spec-named modes.

Only the two `in_table` arms are the deviation. No third
`InBody` fix was made.

## §3. Spec (WHATWG HTML, live text fetched 2026-12-01)

- "In table" (§13.2.6.4.9), `table` **start tag**: "If the stack
  of open elements does not have a `table` element in table scope,
  ignore the token. Otherwise: 1. Repeatedly pop the current node
  off the stack of open elements until a `table` element has been
  popped. 2. Reset the insertion mode appropriately. 3. Reprocess
  the token."
- "In table", `table` **end tag**: same pop + reset, no reprocess.
- "Reset the insertion mode appropriately" (§13.2.6.4): walk the
  stack from the top; first matching node decides (`td`/`th` → in
  cell, `tr` → in row, `tbody`/`thead`/`tfoot` → in table body,
  `caption` → in caption, `colgroup`/`table` → in table,
  `template` → in template, `body` → in body, `html` → before
  head; fragment case substitutes the context element for the
  first node). This is exactly `reset_insertion_mode()`.

## §4. Gate (new, CDP + BiDi)

Scripts: `crates/veyra-bidi/tests/client/puppeteer-nested-tr-bidi.mjs`
and `crates/veyra-devtools/tests/client/playwright-nested-tr.mjs`.
Loopback fixture, `page.goto`, one JSON summary line, exit 0 iff
all checks pass. They join the regression globs
(`playwright-*.mjs` / `puppeteer-*.mjs`) → regressions 183 → 185
(parent to confirm).

Checks (6 in-page; the WPT count is §4.3, measured separately):

1. **Mid-table nested:** outer `rows` = 3, `rows[2].cells[0]`
   = `"second"`, inner table 1 row, no foster-parented `"second"`
   before the table.
2. **Nested table in the LAST outer row** (M154 fixture shape):
   outer rows = 2, inner = 1.
3. **Nested table in the FIRST outer row:** outer rows = 2,
   `rows[1]` = `"second"`.
4. **Top-level table close still lands in body:** `<p id="after">`
   follows `#tTop` in body-children order.
5. **Start-tag arm (title shape):** `#outer`'s next body child is
   `#third`, `#mid` stays nested in `#outer`, `#third` has 1 row
   `"b"` and is a body child.
6. **Stray `<table>` start tag in table context (shape pin):**
   first table 1 row, second table exists in the body with 1 row
   `"b"`.

### §4.1 Results (own runs, new binary `ada0bd86…`)

- BiDi: **6/6**, exit 0 (`m156-logs/gate-bidi.log`, 6 PASS lines).
- CDP: **6/6**, exit 0 (`m156-logs/gate-cdp.log`, 6 PASS lines).

### §4.2 Plan corrections (three, all owned)

1. **Check 1 miscounted the rows (plan §3.1).** The plan says
   outer `rows` length = 2 with `rows[1]` = `"second"`. The
   fixture has THREE outer rows — `o1`, the inner-table row, and
   `"second"`. The inner-table row stays in the tree: the old
   code popped it from the stack of open elements but never
   detached it (a stack pop is not a DOM removal). Corrected:
   rows = 3, `rows[2]` = `"second"`. Evidence: the parsed tree
   printed by the failing unit test
   (`<tbody><tr><td>o1</td></tr><tr><td><table…>…</td></tr><tr><td>second</td></tr></tbody>`).
   The plan §0 "old rows len 1" does not reproduce either: the
   negctl (§4.4) measures the old binary at rows = 2, not 1.
2. **Check 5 as written does not discriminate (plan §3.5).** The
   stray `<table>` after `</tr>` closes a top-level table, so the
   reset lands in `InBody` either way (stack top is `body`) and
   the reprocessed token is pushed identically. Traced by hand
   through every reset landing: `InCell` and `InBody` both
   converge on push + `InTable` for a `<table>` token; only a
   landing in `InRow` / `InTableBody` / `InTable` / `InCaption`
   pops a second table — which needs the popped table's parent
   in the stack to be `tr` / `tbody` / `table` / `caption`. The
   only full-document shape that arranges that is the **title
   shape**: a text-mode element (`<title>`) inside a table
   leaves the mode in "in body" with the table still on the
   stack, so the next `<table>` is pushed directly under it;
   a further `<table>` start tag then pops the inner table and
   the reset lands in "in table", so the token pops the OUTER
   table too and the third table becomes a top-level sibling.
   Check 5 is that shape; the stray shape is kept as check 6
   (a shape pin). Proven discriminating: the unit test
   `nested_table_start_tag_resets_to_in_table` passes on the
   new code and FAILS with only the start-tag arm reverted
   (old tree: `<table id="outer"><table id="mid"></table><table
   id="third">…` — third nested inside outer).
   Check 6 turned out to discriminate anyway, via the end-tag
   arm's cascade: on the old binary the `</table>` of the outer
   fixture leaves `InBody` with the outer table still on the
   stack, so the following `<table id="tStray">` is pushed
   INSIDE it (`straySecond` = `exists,false,1,b` — parent is
   not the body).
3. **The fragment test does not pin the start-tag arm.** The
   first attempt (`fragment_table_context_stray_table_start_tag`)
   passes on the old code too: `last_in_scope` treats the
   fragment context element as a blocker (modern §13.4 — the
   context element is not on the stack for scope checks), so the
   arm's `has_in_scope` guard is false either way and the token
   is ignored in both. The test stays as a fragment-conformance
   pin (the row lands in the context table, no nested table),
   and the honest pin for the reset is the title-shape test
   above.

### §4.3 WPT tree-construction count (check 7, §3.6)

- Before (reverted tree, measured, not assumed):
  **1,316/1,692 = 77.8%** — exactly the documented baseline.
- After: **1,319/1,692 = 78.0%** — **+3, zero newly failing.**
- Flipped tests (all nested-table shapes, from the failure-list
  diff): `tests1.dat#103`
  (`<a><table><td><a><table></table><a></tr><a></table><a>`),
  `tests_innerHTML_1.dat#60` and `#61`
  (`<td><table></table><td>`, two fragment contexts).
- Per-file: `tests1.dat` 90 → 91; `tests_innerHTML_1.dat`
  62 → 64 (inferred: its row is missing from
  `WPT_REPORT.md`'s per-file table; 1,316 − 1,254 listed = 62).
  All other files unchanged. Logs: `m156-logs/wpt-before.log`,
  `m156-logs/wpt-after.log`.

### §4.4 Negctl (vs preserved M155 parent binary)

M155 binary sha verified pre-swap (`b842c94c…`), `pgrep -x veyra`
clean, M156 binary restored cmp-identical after
(`ada0bd86…`).

- BiDi: **2/6** — pass 2, 4; fail 1, 3, 5, 6.
- CDP: **2/6** — identical split, identical values.
- Old values (both drivers): check 1 `rows=2 second=null
  inner=1 foster=true`; check 3 `rows=1 second=null`; check 5
  `v=,outer,false,1,b` (third nested in outer, not a body
  child); check 6 `second=exists,false,1,b` (second table nested
  in outer, not the body). Checks 1, 3, 6 pin the end-tag arm;
  check 5 pins the start-tag arm; checks 2 and 4 already worked.

## §5. Unit tests (`veyra-html --lib`)

`cargo test --offline -p veyra-html --lib`: **29 passed, 0
failed** (22 pre-existing + 7 new). New tests, all in
`tree_builder.rs`:

- `nested_table_mid_row_keeps_following_row` (§4.2.1)
- `nested_table_last_row_still_parses`
- `nested_table_first_row_keeps_following_row`
- `top_level_table_close_returns_to_body`
- `nested_table_start_tag_closes_current_table`
- `fragment_table_context_stray_table_start_tag` (§4.2.3)
- `nested_table_start_tag_resets_to_in_table` (§4.2.2 — the
  start-tag-arm discriminator)

The mid-row test initially asserted the plan's rows = 2 and
failed against the correct tree (3 rows); the test was corrected
to the tree, not the tree to the test (§4.2.1). The title test
was verified to fail with only the start-tag arm reverted.

## §6. Binaries

- Debug `ada0bd8605b02fe236afa335ac988cafb5d68fba7c68f98bc1d3d82592d89fc9`
- Release `dc5008414fc261c3e9d3758f53204c1062e9f40a82b53c28464d4bf84cd5f6f9`
- Preserved in `~/workspace/m156-logs/` as `veyra-m156-debug` /
  `veyra-m156-release` (shas verified equal).

## §7. Parent verification and verdict

## §7. Parent verification and verdict

**Verdict: PASS.** The builder's fix is correct, minimal (one file, two arms), and independently reproduced end to end. Every parent-run suite matches or improves the M155 baseline; no regression anywhere.

**Own builds.** `cargo build --offline` (debug + release) reproduces the builder's shas exactly: debug `ada0bd86…`, release `dc500841…`. Parent copies preserved in `~/workspace/m156-logs-v/` (`veyra-m156-debug` / `veyra-m156-release`), cmp-identical. The battery's `cargo test` run rebuilt the binary differently (the M59/M114 trap), so the parent restored the preserved `cargo build` binary — cmp-identical, sha re-verified — before running any gate suite. `pgrep -x veyra` clean before the swap.

**Own gates.** On the restored binary: `playwright-nested-tr.mjs` (CDP) **6/6**, `puppeteer-nested-tr-bidi.mjs` (BiDi) **6/6**. Check 3 reads `rows=2 second=second` — the exact M154 probe shape, now fixed.

**Own negative control.** Vs the preserved M155 parent binary (sha `b842c94c…` verified before the swap): **2/6 on both drivers**, identical split — pass checks 2 and 4 only, fail 1, 3, 5, 6. The old values match the builder's log exactly.

**Rows-count reconciliation (parent-established, owns the §4.2.1 wording).** The plan §0 "old rows len 1" quoted the M154 probe fixture, which survives at `~/workspace/m154-logs-v/parser-nested-probe.log`: a 2-row shape (`<tr id="o1">` whose cell contains `<table id="in">`, o2 row dropped; `outerRowsLen: 1`, body text `"secondinner"`). The builder's check-1 fixture is a *different* 3-row shape (o1, inner-table row, "second") whose old value is 2. Both are consistent — the builder's "does not reproduce" is imprecise: len 1 DOES reproduce on the M154 shape, and that is exactly gate check 3 (negctl old rows = 1). The 3-row fixture is the right check-1 shape because it discriminates the row count, not just presence.

**Battery (logs `~/workspace/m156-logs-v/`).** Default **1780/0** (1773 + 7 new `veyra-html` tests, exactly as predicted); realtext **1799/1** as-run, effective **1800** — the single failure is the known `microbenchmark_split_sane` flake, re-run isolated **4/4 OK** (same proof as M154); nodefault **1780/0**; stub **66/0**; true-nodefault **103/47**, failed set identical to M155 (diff empty, exit 101 expected); fuzz **2000/2000**, 0 panics, slowest 957 µs (#1710); M11 style ✓, geometry ✓; cross-check **5529** (effective). `veyra-html --lib` 29/29 rides inside the battery default phase.

**Suites.** Regressions **185/185** (the two new nested-tr scripts joined via the globs); raw **16/16**; Gate 3 **23/23**; probes modern **11/11 both** (22 `firstFailure` hits per log, per-site verified — all 11 sites incl. web.dev) + old **3/3**; jscompat **80/0/0 both + 6/6**; `veyra-js --lib` **248/248**.

**WPT.** Tree-construction **1,319/1,692 (78.0%)**, 8 script-on skipped — parent spot-checked the summary line in `~/workspace/m156-logs/wpt-after.log`; the three flipped tests (`tests1.dat#103`, `tests_innerHTML_1.dat#60`, `#61`) are the builder's, zero newly failing.

**Deviations (§4.2), all owned.** (1) Plan check 1 miscounted the 3-row fixture (stack pop ≠ DOM removal) — corrected to the tree, not the tree to the test. (2) Plan check 5 (stray `<table>`) doesn't discriminate — replaced by the title shape, proven discriminating by a unit test that fails with only the start-tag arm reverted; the stray shape kept as check 6. (3) The fragment test doesn't pin the start-tag arm (scope checks treat the fragment context as a blocker) — kept as a fragment-conformance pin, recorded honestly. (4) The gate first used `nextElementSibling` (the M133 gap — doesn't exist) → 4/6, switched to `body.children` order → 6/6. The builder owned each in §4.2; the parent confirms the reasoning and the evidence.

**Audit third verdict (§1.2): frameset.** Real deviation, NOT fixed: the after-head `frameset` arm wrongly sets `InBody`, and Veyra has no `InFrameset` insertion mode at all (live WHATWG says "in frameset"). A whole new insertion mode, out of scope for a parser-mode-reset fix. Recorded as a named follow-up: it joins El's gap chain as item 25, after bfcache (the chain El ordered 2026-12-01 00:47 WIB, after M156).

**Follow-ups.** The gap chain, in order: table/label mutation methods (M157 next) → live `HTMLCollection`/`NodeList` → meter/progress/output value IDL → `location.pathname` pushState → `document.write`/`page.setContent` → `input.name`/`placeholder` + `document.forms` → AX events → BiDi `accessibility` locator → combined-mode pause arbitration → `Headers.set`/`append`/`delete` → `bodyUsed` → `X-HTTP-Method*` + cache-hit `redirected` edge → XHR upload listeners → `Request`/`Response` constructors + statics/`blob()`/`arrayBuffer()` → sibling family → worker `navigator` → import-map `"scopes"` + worker import maps → `location.hash` setter + `assign`/`replace`/`reload` → `ErrorEvent`/`DOMException` → timer/inline-handler throws via `window.onerror` → `TextEncoder`/`TextDecoder` → WebSocket binary-frame delivery → iframe/sub-frame + shadow DOM → bfcache → frameset. M79, Bab IV, and fault isolation stay parked; the storage login re-test stays blocked on El's valid certificate.
