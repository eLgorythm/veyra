# M154 Evaluation — Table-structure IDL + label IDL

## §0. Summary (builder)

M154 closes both named M153 §5.2 DOM gaps, read-only Tier 1, in ONE
file (`crates/veyra-js/src/bindings.rs`) plus two new gate scripts.
No engine (`veyra-engine-api` / `veyra-core` / `veyra-net` /
`veyra-dom`) change — as the plan expected.

Gate 1: table-label IDL **30/30 CDP** (`playwright-table-label-idl.mjs`,
Playwright 1.65.0) and **27/27 BiDi**
(`puppeteer-table-label-idl.mjs`, Puppeteer 25.19.0), both re-run
green after the negctl binary restore. Negctl vs the preserved M153
parent binary (sha `4262c2dd…`, verified before the swap):
**1/30 CDP, 1/27 BiDi** — the single pass is check 25
(`hidden.labels === undefined`, renumbered from 24 by the fix-up),
which is vacuous on the old tree
(the property does not exist at all there); every other check fails,
and the oracle fails on the old tree with the exact crash the plan
pinned: `TypeError: cannot convert 'null' or 'undefined' to object`.

**M154 fix-up (same task, after the builder's §0–§6 above):**
`table_rows` now implements the WHATWG filter — a `tr` counts only
when its nearest table ancestor is the table itself, so rows of a
nested table are EXCLUDED from the outer table's `rows` (the
plan's literal "all `tr` descendants" rule was wrong; the §5.1
nested-table deviation is CLOSED, not documented). The unit test
`nested_table_rows_included_per_plan` was replaced by
`nested_table_rows_excluded_per_whatwg`, and a new named gate
check 15 (`15-nested-table-rows`, nested-table fixture, both
scripts) pins the exclusion plus `rowIndex` against the nearest
table — gate totals **29/29 → 30/30 CDP, 26/26 → 27/27 BiDi**,
label checks renumbered 15–26 → 16–27, oracle 27–29 → 28–30
(CDP). One real finding from the fix-up: the HTML parser drops a
`<tr>` that follows a nested-table cell (open parser gap, §5.3) —
the gate fixture therefore puts the nested table in the LAST
outer row. `veyra-js --lib` still **248/248** (6 tests, one
renamed). Binaries preserved in `~/workspace/m154-logs/` (fix-up
builds, OVERWRITING the builder's): debug
`ab5075e8d4d282522ce3a6af6121255eeea32535f5fc26841945a2cad0b9cb71`,
release
`0e53c345659fe7c167ae0a681374655b9e9eef6bdef4015020534b4126eb16af`.
The fix-up's own verification is appended in §6 ("Fix-up
verification"); the builder's tallies below are unchanged except
where the fix-up supersedes them (gate totals, negctl, shas).

Unit tests: 6 new tests in `bindings::table_label_tests`,
`veyra-js --lib` **248/248** (242 + 6). Builds: `cargo build
--offline` debug + release, exit 0. Binaries preserved in
`~/workspace/m154-logs/` (fix-up builds, OVERWRITING the
builder's `e2a0bbe4…` / `07e35dff…`): debug
`ab5075e8d4d282522ce3a6af6121255eeea32535f5fc26841945a2cad0b9cb71`,
release
`0e53c345659fe7c167ae0a681374655b9e9eef6bdef4015020534b4126eb16af`.

Per the task scope the builder ran builds + gates + negctl + lib
unit tests only (no battery / regressions / raw / Gate 3 / probes /
jscompat drivers — those are the parent's, with its own drivers).
Expected deltas when the parent runs them: regressions 180 → 182
(both new scripts join via the globs), `veyra-js --lib` 242 → 248,
everything else identical to the M153 baseline.

## §1. What changed (code)

### `crates/veyra-js/src/bindings.rs` (only Rust file touched)

- Constructor table (`:2295-2334`): four new rows —
  `("HTMLLabelElement", &["label"])` (:2312),
  `("HTMLMeterElement", &["meter"])` (:2321),
  `("HTMLOutputElement", &["output"])` (:2323),
  `("HTMLProgressElement", &["progress"])` (:2328). `<label>` was
  `HTMLUnknownElement` before; `<meter>` / `<output>` /
  `<progress>` had no constructor at all. No other IDL for the
  three (constructor existence only, per plan §0).
- Dispatch in `build_html_tag_proto` (:2380-2425): new arms for
  `HTMLTableElement` / `HTMLTableSectionElement` /
  `HTMLTableRowElement` / `HTMLTableCellElement` /
  `HTMLLabelElement`, a shared `.labels` arm for
  `HTMLButtonElement` / `HTMLMeterElement` / `HTMLOutputElement` /
  `HTMLProgressElement`, and `.labels` added to the existing
  `HTMLInputElement` | `HTMLTextAreaElement` and `HTMLSelectElement`
  arms (after their own install fns).
- Helpers (:2993-3173), all pure tree walks over `NodeRef` using
  the already-imported `veyra_dom` traversal API
  (`descendants_inclusive`, `parent_node`):
  - `element_children` (:2993), `descendant_elements_with_tag`
    (:3008, `tag_name_lower` comparison so a
    `createElement("TR")` still matches),
    `first_child_element` (:3016), `child_elements_with_tag`
    (:3023), `closest_ancestor_with_tags` (:3032), `tree_root`
    (:3045).
  - `table_rows` (:3061) — **M154 fix-up (corrected WHATWG
    filter):** a `tr` counts only when its nearest table ancestor
    is the table itself (walk up via `parent_node`; the first
    table element hit must be the target table). Rows of a nested
    table are excluded from the outer table's `rows`. The
    builder's original "every `tr` descendant" version was the
    plan's literal rule and was WRONG per WHATWG; fixed here,
    with the §5.1 deviation entry removed. `row_index` inherits
    the fix for free (it resolves the nearest table first, then
    indexes into that table's `rows`).
  - `section_rows` (:3066), `row_cells` (:3071),
    `row_index` (:3085), `section_row_index` (:3100),
    `cell_index` (:3113).
  - `is_labelable` (:3129) — button / input (not hidden) / meter
    / output / progress / select / textarea; the hidden check
    reuses `input_type_of` (:705, lowercases + falls back to
    `"text"`).
  - `label_control` (:3142) — first labelable descendant in tree
    order, else the first labelable element in the label's tree
    whose `id` equals `htmlFor`, else `None`.
  - `labels_of` (:3161) — every `<label>` in the element's tree
    whose `label_control` IS this element (pointer equality),
    tree order.
- Install fns (:3175-3351), all `define_accessor` over
  `native_fn` getters returning fresh `wrap_node_list` snapshots
  (or `wrap_node` / `null` / numbers for the scalar getters):
  `install_table_members` (:3175: `rows`, `caption`, `tHead`,
  `tFoot`, `tBodies`), `install_table_section_members` (:3217:
  `rows`), `install_table_row_members` (:3233: `cells`,
  `rowIndex`, `sectionRowIndex`), `install_table_cell_members`
  (:3266: `cellIndex`), `install_label_members` (:3283:
  `htmlFor` get/set + `control` getter-only),
  `install_labels_accessor` (:3335: shared `.labels` getter).
  The `htmlFor` setter mirrors the `input.type` setter pattern:
  updates the `for` attribute, `mark_mutated`, and records one
  `MutationEvent::Attributes` record when the value changed.
- Unit tests: `#[cfg(test)] mod table_label_tests` (:9913-10117),
  6 tests on hand-built `Node` trees (no JS runtime): table rows
  interleave, section rows + indices, cells + cellIndex, label
  control (explicit / implicit / null / descendant-wins),
  labels (explicit / implicit / multiple / empty / hidden),
  nested-table rows (pins the WHATWG exclusion — M154 fix-up;
  the builder's `nested_table_rows_included_per_plan` was
  replaced by `nested_table_rows_excluded_per_whatwg`).

### Gate scripts (new files, no other changes)

- `crates/veyra-devtools/tests/client/playwright-table-label-idl.mjs`
  (**30** named checks: table 1–15, label 16–27, oracle 28–30).
- `crates/veyra-bidi/tests/client/puppeteer-table-label-idl.mjs`
  (**27** named checks: table 1–15, label 16–27; no oracle, plan §4).
- Check 15 (M154 fix-up, both scripts): nested-table fixture
  (`t5` outer with rows `o1,o2`, `t6` inner with row `i1` inside
  `o2`'s cell) asserting `t5.rows` is exactly `o1,o2`,
  `t6.rows` is exactly `i1`, and `rowIndex` is `0,0,1` for
  `i1,o1,o2` (nearest-table resolution). The nested table sits
  in the LAST outer row because the parser drops a `<tr>` that
  follows a nested-table cell (open parser gap, §5.3).
- Both serve a loopback fixture over `http://127.0.0.1:0`
  (`page.goto`, no `setContent`), spawn the debug binary, print
  one JSON summary line, exit 0 iff all checks pass. Both join
  the regression globs (`playwright-*.mjs` / `puppeteer-*.mjs`).

## §2. Spec (WHATWG HTML)

Implemented to plan §2's stated rules, which the builder treated
as the contract (the builder did NOT independently re-read the
live WHATWG text — the plan's §2 already states each rule with
its edge cases; the one place the plan's rule and the WHATWG
filter are known to differ is documented as a deviation in §5.1
below, not hidden).

- `table.rows`: a `tr` counts only when its nearest table
  ancestor is the table itself — i.e. a `tr` that is a child of
  the table, or a child of a thead/tbody/tfoot child of the
  table — in tree order (thead/tbody/tfoot interleaved, NOT
  grouped by section). **M154 fix-up (corrected rule):** the
  builder's original §2 wording ("all `tr` descendants") was
  the plan's literal rule and was WRONG — WHATWG excludes a
  `tr` inside a nested table. Fixed in the fix-up; the §5.1
  deviation entry is removed.
- `caption` / `tHead` / `tFoot`: first child element of that tag,
  else `null`. `tBodies`: `tbody` element children, tree order.
- `section.rows`: `tr` element children of the section.
- `row.cells`: `th` + `td` element children. `rowIndex`: index in
  the table's `rows` (−1: no table ancestor). `sectionRowIndex`:
  index in the section's `rows` (−1: no section ancestor — a `tr`
  directly under `table`).
- `cell.cellIndex`: index in the row's `cells` (−1: no `tr` parent).
- `label.htmlFor`: reflects the `for` content attribute (`""`
  when absent). `label.control`: first labelable descendant in
  tree order, else the first labelable element in the document
  whose `id` equals `htmlFor`, else `null` (descendants first,
  then the `for` target).
- `.labels`: all `label` elements in the document (tree order)
  whose labelled control is this element — explicit (`for` +
  matching `id`) plus implicit (wrapping). `input[type=hidden]`
  is NOT labelable: `.labels` is `undefined` on it — plan §3.1
  shape (b): the getter exists on the prototype but returns
  `undefined` for hidden inputs (a per-type absence cannot live
  on a per-constructor prototype).

## §3. Gates

### Gate 1 — CDP (`playwright-table-label-idl.mjs`, 30/30)

Table: mixed thead/tbody/tfoot table rows `h1,h2,r1,r2,f1,r3`
(the tfoot row BEFORE the second tbody row pins the interleave
rule); td-only table 1 row; empty table `[]`; caption `"Cap"` /
null; tHead `"thd"` / null; tFoot `"tft"` / null; tBodies
`"b1,b2"` / empty; section rows `2,2,1,1`; cells `"TH,TD"`;
rowIndex `"0,1,2,3,4,5"`; sectionRowIndex `"0,1,0,1,0,0"`;
cellIndex `"0,1"` + detached cell/tr → `−1`; direct-tr
(appendChild, bypassing the parser) `sectionRowIndex −1,
rowIndex 0, rows 1`; snapshot `1,1,2,2,2` (pushing to the
returned array leaves the DOM at 1; appending a real row makes
`rows` 2 while the old snapshot stays 2).

Label: htmlFor `"nm|"` (wrapping label `""`); htmlFor set
`"plain|plain|ghost"` (attribute + control update, then
restore); control explicit `"nm"`, implicit `"wp"`, null
`"true,true"`, descendant-wins `"inner"`; labels explicit
`"1|Name|2|First,Second"`, implicit `1`, empty `"0,true"`,
hidden `undefined`, other tags `"1,1,1,1,1,1"`; instanceof all
`true` + `div.labels === undefined`.

Oracle: `page.ariaSnapshot()` on the `/oracle` th-page does NOT
throw and contains `columnheader "Col"`; the for-labelled
(`"Email"`) and wrapping-labelled (`"Phone"`) textboxes are
both named; the M153 pin shapes are present (heading
`"Welcome"`, button `"Save it"`, textbox `"Name"`, link `"Go"`).
Log: `~/workspace/m154-logs/gate-table-label-cdp.log` (+
`.err` per-check lines; re-run after the negctl restore:
`gate-table-label-cdp-rerun.log`, also 29/29). Fix-up logs:
`gate-table-label-cdp-fixup.log` / `.err` (30/30),
`gate-table-label-cdp-fixup-rerun.log` (30/30 after the
negctl restore), `gate-table-label-cdp-fixup-negctl.log`
(1/30).

### Gate 1 — BiDi (`puppeteer-table-label-idl.mjs`, 27/27)

Same 26 table + label checks, same observations, no oracle.
Log: `~/workspace/m154-logs/gate-table-label-bidi.log`
(re-run after restore: `gate-table-label-bidi-rerun.log`,
also 26/26). Fix-up logs: `gate-table-label-bidi-fixup.log`
(27/27), `gate-table-label-bidi-fixup-rerun.log` (27/27 after
the negctl restore), `gate-table-label-bidi-fixup-negctl.log`
(1/27).

### Negctl — M153 parent binary (sha verified `4262c2dd…`)

Swap: `cp ~/workspace/m154-logs-v/veyra-m153-debug
target/debug/veyra` (sha re-checked after the copy:
`4262c2dd…`), both gates, restore with `cp
~/workspace/m154-logs/veyra-m154-debug target/debug/veyra`
+ `cmp` (silent = identical) + sha (`e2a0bbe4…`).
CDP **1/29**, BiDi **1/26** — the single pass in both is check 24
(`hidden.labels === undefined`), vacuous on the old tree: the
`.labels` accessor does not exist there at all, so the read is
`undefined` either way (same shape as the M153 negctl's vacuous
check 13). Everything else fails, including the oracle: checks
27/28 fail with `TypeError: cannot convert 'null' or
'undefined' to object` — the plan's exact crash pin
(`table.rows === undefined` → `.length` throws), reproduced
verbatim on the old binary. Logs:
`gate-table-label-cdp-negctl.log` / `.err`,
`gate-table-label-bidi-negctl.log` / `.err`.

**Fix-up negctl (same M153 parent binary, sha re-verified
`4262c2dd…` before the swap): CDP 1/30, BiDi 1/27.** The single
pass in both is now check 25 (the same vacuous hidden-labels
check, renumbered by the new check 15); the new check 15 fails
on the old binary with `v=undefined` (the `nestedRows` take
throws there because `t5.rows` is `undefined` on the old
tree). Restore: the fix-up binary
was restored with `cmp` (identical) + sha (`ab5075e8…`) — note
the restore first copied the WRONG preserved binary (the
builder's pre-fix-up `e2a0bbe4…`), caught because the sha after
the copy did not match the fix-up build; a forced rebuild
(`touch bindings.rs`, per the M153 mtime lesson) reproduced
`ab5075e8…` exactly, and both gates were re-run green on the
restored binary (30/30 + 27/27). Logs:
`gate-table-label-cdp-fixup-negctl.log` / `.err`,
`gate-table-label-bidi-fixup-negctl.log` / `.err`,
`gate-table-label-cdp-fixup-rerun.log` / `.err`,
`gate-table-label-bidi-fixup-rerun.log` / `.err`.

## §4. Plan corrections and deviations

1. **Gate check 7 was wrong, not the engine (builder's first run:
   28/29).** The check asserted `t2.tBodies.length === 0` for
   `<table id="t2"><tr><td>only</td></tr></table>` — but the HTML
   parser wraps a bare `<tr>` directly under `<table>` in an
   implied `<tbody>` (correct per HTML parsing), so `t2` HAS one
   tbody. The check now asserts emptiness on the empty table
   `t3` instead (both scripts). The engine was right; the gate
   was fixed.
2. **Nested-table rows — the plan's rule was WRONG, not the
   engine (M154 fix-up).** The plan stated `table.rows` as
   "all `tr` descendants"; WHATWG counts only a `tr` whose
   nearest table ancestor is the table itself. `table_rows`
   now implements the filter (walk up via `parent_node`; the
   first table hit must be the target table), the unit test
   `nested_table_rows_included_per_plan` was replaced by
   `nested_table_rows_excluded_per_whatwg`, and gate check 15
   pins the exclusion on both drivers. The §5.1 deviation
   entry is REMOVED. One knock-on finding: the HTML parser
   drops a `<tr>` that follows a nested-table cell (open parser
   gap, §5.3) — the gate fixture puts the nested table in the
   LAST outer row because of it.
3. **No engine changes** — as the plan expected (§3: "expected-
   only file" `bindings.rs` held; id lookup for `label.control`
   uses the existing `descendants_inclusive` traversal, no new
   engine API).
4. **`htmlFor` setter records a mutation** (one
   `MutationEvent::Attributes` record on change, like the
   `input.type` setter). Not pinned by any gate check; observable
   only via `MutationObserver`.
5. **No plan correction to the implementation shape was needed:**
   the seven labelable constructors, the shared
   `install_labels_accessor`, the snapshot-array precedent, and
   the §3.1 shape (b) for hidden inputs all held as written.

## §5. Deviations, open notes, and behavior notes

### §5.1 Documented deviations (not bugs)

- **Hidden-input `.labels` shape (b):** the getter exists on
  `HTMLInputElement.prototype` and returns `undefined` for
  `type=hidden`, where the spec has no property at all on the
  element. A per-type absence cannot live on a per-constructor
  prototype. Gate check 25 pins (b) explicitly.
- **Snapshot arrays, not live collections:** `rows` / `cells` /
  `tBodies` / `.labels` return fresh plain JS arrays. A re-read
  reflects the new tree; mutating the returned array does not
  touch the DOM (gate check 14). Veyra has no `NodeList` /
  `HTMLCollection` class.
- **`.labels` is per-constructor, not on `HTMLElement`:**
  `div.labels` stays `undefined` (gate check 27).

### §5.2 Out of scope (plan §0, unchanged)

All mutation methods (`insertRow` / `deleteRow` /
`createTHead` / `deleteTHead` / `createTBody` / `createCaption`
/ `deleteCaption` / `insertCell` / `deleteCell`, and the `tHead` /
`tFoot` / `caption` setters); `NodeList` / `HTMLCollection`
classes; shadow-DOM label association; `form` association;
`meter` / `progress` / `output` value IDL beyond constructor
existence.

### §5.3 Notes

- **Parser drops a `<tr>` after a nested-table cell (M154
  fix-up finding, OPEN — pre-existing parser gap, not a
  `table.rows` bug).** Fixture
  `<table><tr><td><table>…</table></td></tr><tr>…</tr></table>`
  parses with the second outer row GONE (its text content
  foster-parented before the table); the inner table itself
  parses fine, and `table.rows` on the parsed tree is correct
  (`t5.rows` is just the first row). With the nested table in
  the LAST outer row, the whole fixture parses correctly. The
  gate fixture uses the last-row shape because of this; a
  parser fix is a separate milestone, not this fix-up.

- **Duplicate `id`s:** `label.control`'s `for` step returns the
  first element in tree order that satisfies BOTH `id == for`
  AND labelable (plan §2 wording). If the first id-matching
  element is not labelable but a later duplicate-id element is,
  the later one wins. `.labels` is exact in the other direction:
  a label counts only when its computed control IS the element.
- **Detached trees:** `label.control` / `.labels` search the
  root of the label's/element's own tree (walked up via
  `parent_node`), so a detached subtree behaves like its own
  document. Not gate-pinned.
- **The parser implies `tbody`:** a bare `<tr>` under `<table>`
  in parsed HTML lands in an implied tbody (see §4.1) — so
  `sectionRowIndex === -1` for a direct-tr is reachable only via
  `appendChild`/`createElement`, which is how the gate pins it
  (check 13).

## §6. Verification tallies (builder's own runs)

All logs in `~/workspace/m154-logs/` (builder) — the parent's
logs live in `~/workspace/m154-logs-v/`.

- Builds: `cargo build --offline` debug exit 0
  (`build-debug.log`, 38.53 s — includes the `cargo check` and
  test-compile runs before it) + release exit 0
  (`build-release.log`, 2m 27 s). A VM/service restart killed
  the first combined build command mid-release-compile (debug
  had already finished); the release build was re-run alone
  afterwards — no source changed between the two, and the
  debug binary's sha is the same in both runs' records.
- `cargo check --offline -p veyra-js --lib` exit 0
  (`build-check.log`; 3 pre-existing warnings, none from M154:
  two `let mut shared` in `bindings.rs:941/962` + one in
  `observer.rs:215`). One compile error on the first check
  (borrow of a temporary in the `htmlFor` getter) fixed by
  binding the attribute to a local `String` first.
- Unit tests: `cargo test --offline -p veyra-js --lib`
  **248/248** (`unit-veyra-js-lib.log`); the 6 new
  `table_label_tests` pass (`unit-table-label.log`).
- Gates: CDP **29/29** exit 0, BiDi **26/26** exit 0 (both also
  re-run 29/29 + 26/26 after the negctl binary restore).
- Negctl (M153 parent binary, sha verified `4262c2dd…` before
  the swap): CDP **1/29**, BiDi **1/26** (single pass = check 24,
  vacuous — §3). Binary restored `cmp`-identical
  (`e2a0bbe4…`).
- Binaries (preserved in `~/workspace/m154-logs/` — fix-up builds,
  OVERWRITING the builder's `e2a0bbe4…` / `07e35dff…`; see the
  fix-up paragraph at the top of §0 and the fix-up block in §6):
  - debug `ab5075e8d4d282522ce3a6af6121255eeea32535f5fc26841945a2cad0b9cb71`
  - release `0e53c345659fe7c167ae0a681374655b9e9eef6bdef4015020534b4126eb16af`
- Files changed: `crates/veyra-js/src/bindings.rs` (+~420 lines
  incl. tests), `crates/veyra-devtools/tests/client/playwright-table-label-idl.mjs`
  (new), `crates/veyra-bidi/tests/client/puppeteer-table-label-idl.mjs`
  (new). Nothing else in the repo was touched by the builder.
- NOT run by the builder (per the task scope — parent's drivers):
  battery, regressions (expected 180 → 182), raw, Gate 3,
  probes, jscompat, `veyra-engine-api --lib` (untouched crate).
  Baselines the parent re-checks (M153): battery
  1761/1781/1761/66, TND 103/47, fuzz 2000/2000, M11 ✓✓,
  cross-check 5472; raw 16/16; Gate 3 23/23; probes 11/11 both +
  old 3/3 effective; jscompat 80/0/0 both + 6/6; CDP 91 methods /
  16 domains, BiDi 39 arms.

### Fix-up verification (M154 fix-up, own runs — all logs in `~/workspace/m154-logs/`)
- Builds: `cargo build --offline` debug exit 0
  (`build-debug-fixup.log`, 39.17 s) + release exit 0
  (`build-release-fixup.log`, 2m 25 s). No new warnings
  (the same 3 pre-existing `veyra-js` warnings).
- Unit tests: `cargo test --offline -p veyra-js --lib`
  **248/248** (`unit-veyra-js-lib-fixup.log`), incl. the new
  `bindings::table_label_tests::nested_table_rows_excluded_per_whatwg`.
- Gates on the fix-up binary: CDP **30/30** exit 0
  (`gate-table-label-cdp-fixup.log`), BiDi **27/27** exit 0
  (`gate-table-label-bidi-fixup.log`); check 15 passes on both
  (`v=2,o1,o2,1,i1,0,0,1`).
- Negctl (M153 parent binary, sha verified `4262c2dd…` before
  the swap): CDP **1/30**, BiDi **1/27** (sole pass = check 25,
  vacuous — §3). Restore mishap, owned: the first restore
  copied the builder's pre-fix-up binary (`e2a0bbe4…`); caught
  by the sha check, fixed by a forced rebuild (`touch
  bindings.rs` — the M153 mtime lesson: cargo silently no-ops
  a rebuild over a clobbered binary with an old mtime), which
  reproduced the fix-up debug sha `ab5075e8…` exactly.
  Both gates re-run green on the restored binary (30/30 +
  27/27, `gate-table-label-*-fixup-rerun.log`).
- Binaries preserved in `~/workspace/m154-logs/`
  (OVERWRITING the builder's): debug `ab5075e8…`, release
  `0e53c345…` (`cmp`-identical to `target/`).
- Files changed by the fix-up: `crates/veyra-js/src/bindings.rs`
  (`table_rows` filter + doc comment, unit test replaced),
  both gate scripts (fixture + observation + check 15 +
  renumbering), this eval doc (§§0–6), plus the edit script
  `~/workspace/m154-logs/add-nested-check.py`. The scratch
  probe (`probe-nested-tmp.mjs`) was deleted after use.
- NOT run by the fix-up (parent's drivers, same scope as the
  builder's): battery, regressions (expected 180 → 182 with
  both new scripts joining via the globs), raw, Gate 3,
  probes, jscompat. No other tallies move: `veyra-js --lib`
  stays 248/248, everything else identical to the M153
  baseline.


## §7. Parent verification and verdict

**Verdict: PASS.** Every parent run below is on the parent's own
`cargo build --offline` binary, in `~/workspace/m154-logs-v/`.
The parent's binary reproduces the fix-up agent's shas exactly
(debug `ab5075e8…`, release `0e53c345…`, `cmp`-identical), and
both are preserved in `~/workspace/m154-logs-v/` as well as in
`~/workspace/m154-logs/` — so the next milestone's negctl has a
parent-preserved M154 binary to swap against.

### §7.1 Own builds and gates

- `cargo build --offline` debug + release, exit 0. Shas match
  the fix-up agent's exactly (debug `ab5075e8d4d282522ce3a6af6
  121255eeea32535f5fc26841945a2cad0b9cb71`, release
  `0e53c345659fe7c167ae0a681374655b9e9eef6bdef4015020534b4126
  eb16af`).
- Gates on the parent binary: CDP **30/30**, BiDi **27/27**,
  exit 0 both (`gate-table-label-cdp.log` / `.err`,
  `gate-table-label-bidi.log` / `.err`).
- Negctl vs the preserved M153 parent binary (sha `4262c2dd…`
  verified before the swap, `pgrep -x veyra` clean): CDP
  **1/30**, BiDi **1/27**, exit 1 both. The single pass in both
  is check 25 (hidden-labels, vacuous — the property does not
  exist at all on the old tree). Oracle checks 28/29/30 fail
  on the old binary with the plan's pinned crash. Binary
  restored `cmp`-identical (`ab5075e8…`) first time — no
  restore mishap on the parent side (contrast the fix-up's own
  wrong-copy incident in §3, which its sha check caught).
- `veyra-js --lib` **248/248** including the 6
  `table_label_tests` (counted in the battery default phase;
  the fix-up's `unit-veyra-js-lib-fixup.log` agrees).
  `veyra-engine-api --lib` untouched (39/39 in the battery;
  no new failures attributable to it).

### §7.2 Battery

All phases in `~/workspace/m154-logs-v/battery-progress.txt`,
`--no-fail-fast`, driver copied from m153-logs-v with `L=`
updated in all four drivers (diff vs m153 = only the `L=` lines):

| phase | M154 | M153 baseline |
|---|---|---|
| default | **1767/0** | 1761/0 |
| realtext | **1786/1 as-run → 1787/0 effective** | 1781/0 |
| nodefault | **1767/0** | 1761/0 |
| stub | **66/0** | 66/0 |
| true-nodefault (TND) | **103/47** | 103/47 |
| fuzz | **2000/2000, slowest 689 µs** | 2000/2000, 791 µs |
| M11 | **✓✓** | ✓✓ |
| cross-check | **5490 effective** | 5472 |

- The +6 per phase is exactly the six new `table_label_tests`
  (1767 = 1761 + 6, three phases; stub and TND unchanged).
  Cross-check 5490 = 5472 + 18 (6 tests × 3 phases).
- The single realtext failure is `microbenchmark_split_sane`
  (`text::real::resolve_microbench`, `veyra-layout`) — a KNOWN
  flake (isolated 4/4 in the past), unrelated to M154 (it is a
  timing microbenchmark in the layout crate; M154 touched only
  `veyra-js/src/bindings.rs`). Confirmed by isolated re-run:
  `cargo test --offline --features real-text -p veyra-layout
  microbenchmark_split_sane` → **4/4 pass**
  (`isolated-microbenchmark_split_sane.log`). Effective
  realtext is therefore 1787/0.
- TND failed set is IDENTICAL to M153: the parent diffed the
  `^test .+ ... FAILED` name lines between
  `battery-true-nodefault.log` in m153-logs-v and m154-logs-v —
  the only diff lines are two `test result:` summary lines whose
  timings differ by 0.01 s (0.00 s vs 0.01 s, 0.02 s vs 0.03 s).

### §7.3 Regressions, raw, Gate 3, probes, jscompat

- Regressions: **182/182, fail=0**
  (`regressions-driver.log`). Both new gate scripts joined via
  the globs as expected (180 → 182); the per-check lines in the
  reg logs show the oracle checks passing with the new roles
  (`columnheader "Col"`, `cell "Cell"`) — the M154 fix working
  end-to-end inside the regression suite, not just in the
  standalone gate.
- Raw: **16/16** (`raw-driver.log`). Gate 3: **23/23**
  (`gate3-driver.log`). Both exit 0.
- Probes: modern **11/11 CDP + 11/11 BiDi** (22
  `firstFailure: null` hits per modern log — 11 sites × 2
  lines, both the plain and JSON forms); old probe **3/3**
  (example, hackernews, wikipedia, all `firstFailure: null`).
- jscompat: BiDi **80/0/0**, CDP **80/0/0**, cross-path **6/6**
  (`jscompat-bidi.log` / `jscompat-cdp.log` /
  `jscompat-both.log`); 80 `PASS` lines in each `.err`, zero
  `FAIL` lines anywhere. No jscompat row moves (M154 adds DOM
  IDL, not JS-language surface).
- CDP count unchanged: **91 methods / 16 domains** (no
  devtools change in this milestone). BiDi unchanged at **39
  arms**.

### §7.4 The parser gap — parent's own probe confirms it is pre-existing, not an M154 bug

The fix-up's §5.3 claim (the parser drops a `<tr>` that follows
a nested-table cell) was re-probed by the parent with an
independent scratch script (deleted after use;
`parser-nested-probe.log`):

- Mid-table nested shape: outer `rows` = only `o1` (len 1);
  the `o2` element is GONE from the tree; its text `second`
  is foster-parented BEFORE the `<table>` (`bodyText
  "secondinner"`, `bodyHTML` starting `second<table id="t">…`).
  The inner table itself parses fine (1 row).
- So `table.rows` on the parsed tree is CORRECT — it can only
  return what the parser kept. The loss happens in the HTML
  parser, before any IDL code runs, and it predates M154 (the
  parser never handled this shape). The gate fixture's
  last-row placement is the right workaround, and a parser fix
  is a separate milestone (follow-up, §7.5).

### §7.5 What stays open

- **Parser drops a `<tr>` after a nested-table cell** (NEW,
  §5.3 / §7.4) — pre-existing HTML parser gap; a parser fix is
  a separate milestone, not M154.
- **Table/label mutation methods** (§5.2) — `insertRow` /
  `deleteRow` / `createTHead` / `deleteTHead` / `createTBody` /
  `createCaption` / `deleteCaption` / `insertCell` /
  `deleteCell` + the `tHead` / `tFoot` / `caption` setters.
- **Live `HTMLCollection` / `NodeList` classes** (§5.1) —
  snapshots stay the documented shape until a live-collection
  milestone lands.
- **`meter` / `progress` / `output` value IDL** (§5.2) —
  constructor existence only in M154.
- **AX events `loadComplete` / `nodesUpdated`** (M153 §5.2) and
  **BiDi `accessibility` locator** (M153 §4b) — untouched by
  M154, still open.
- **BiDi `userContext` in event payloads** (research
  2026-11-30) — deferred option A from the re-run-5 close;
  El tapped it, then redirected to M154 (B). Still parked,
  not cancelled.

### §7.6 Notes on the record

- The parent's negctl restore was clean on the first copy
  (`cmp` silent + sha `ab5075e8…`); the fix-up's wrong-copy
  incident (§3) is a builder-side process note only, and its
  own sha check caught it before any gate ran on the wrong
  binary — the mechanism worked as designed.
- The battery's realtext flake is the third appearance of
  `microbenchmark_split_sane` as a lone realtext failure; the
  isolated re-run (4/4) is the standing proof procedure, and
  it held again. No tally was adjusted without that proof:
  the as-run 1786/1 is recorded above alongside the effective
  1787/0.
- Both M153 §5.2 gaps named in the plan are now CLOSED by
  this milestone: the `<th>` ariaSnapshot crash (oracle checks
  28–30 pass on the new binary, fail on the old one with the
  pinned `TypeError`) and the label IDL surface
  (`input.labels` / `label.control` / `label.htmlFor`).
  No engine (`veyra-engine-api` / `veyra-core` / `veyra-net` /
  `veyra-dom`) file was touched; the entire change is
  `bindings.rs` (+~420 lines) plus the two gate scripts.
