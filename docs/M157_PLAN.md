# M157 — Table mutation methods (`insertRow` / `deleteRow` / `createTHead` / …)

Chain item 1 of 25. El ordered the whole gap list fixed after M156
(2026-12-01 00:47 WIB: "Perbaiki semua bug/gap tersebut dulu" +
"Setelah m156"), chain-style, no choice per milestone. M157 is the
first item: table/label mutation methods, the M154 out-of-scope item.

## §0. Context

M154 shipped table-structure + label IDL as getters only
(`table.rows/caption/tHead/tFoot/tBodies`, section `rows`, row
`cells/rowIndex/sectionRowIndex`, cell `cellIndex`, label
`htmlFor/control/.labels`). The mutation methods were explicitly out
of scope. Today `typeof table.insertRow === 'undefined'` on every
table constructor, and likewise for all 12 methods below.

Baseline: M156 DONE & verified (gate 6/6 both, battery
1780/1800-eff/1780/66, regressions 185/185, jscompat 80/0/0 both,
WPT 1,319/1,692). CDP 91 methods / 16 domains, BiDi 39 arms —
M157 adds no protocol surface.

## §1. Audit findings (parent, from the code)

All in `crates/veyra-js/src/bindings.rs` (10,131 lines) unless noted.

1. **Zero methods exist.** `grep` for
   `insertRow|deleteRow|createTHead|deleteTHead|createCaption|
   deleteCaption|createTFoot|deleteTFoot|insertCell|deleteCell`
   returns nothing. The install sites are ready: `install_table_members`
   (:3182), `install_table_section_members` (:3225),
   `install_table_row_members` (:3240), `install_table_cell_members`
   (:3274), dispatched by the `match ctor` in `build_html_tag_proto`
   (:2416-2420). Methods install with `set_method(&proto, ctx, state,
   "name", arity, closure)` — see `appendChild` (:1442).
2. **All DOM primitives exist.** `append_child`, `insert_before`,
   `remove_child` are already imported from `veyra_dom` (:81-83) and
   used by `appendChild`/`insertBefore`/`removeChild`. Element
   creation is `Node::element(&tag)` + `wrap_node(...)` — the exact
   `createElement` path (:4298-4312). "Creating a table element" in
   the spec means creating in the table's node document; Veyra has
   one document per context, so no document lookup is needed.
3. **Helpers to reuse.** `table_rows` (:3063, WHATWG filter —
   a `tr` counts only when its nearest table ancestor is the
   target), `section_rows` (:3075), `row_cells` (:3080),
   `first_child_element` (:3016), `child_elements_with_tag` (:3023),
   `parent_node` / `previous_sibling` / `next_sibling` (imported).
4. **Errors.** `throw_named(ctx, name, message)` (:572) builds a
   named `Error` via `from_opaque`, so the thrown value's `.name`
   reads as the spec name — the existing convention
   (`createElementNS` invalid name, :4343). There is NO
   `IndexSizeError` mapping anywhere yet; use
   `throw_named(ctx, "IndexSizeError", ...)`.
5. **Index coercion.** No `arg_long` helper exists. Precedent:
   `ToIntegerOrInfinity` one-liner at :6245-6250 (`to_number` +
   truncate) and the `:7649` pattern (`to_number(...).unwrap_or(0.0)
   as i64`). WebIDL `long` is ToNumber → truncate → wrap mod 2^32;
   for the gate, pin omitted → -1, integer, -1, and 1.5 → 1
   (truncation, not rounding).
6. **Mutation observability.** `appendChild` (:1442-1460) captures
   the old parent/siblings BEFORE the move, calls
   `mark_mutated(state)` (:684), then `record_dom_mutation(state,
   ctx, MutationEvent::ChildList { ... })` (:924). Every M157
   mutation must do the same, so MutationObserver (M23) sees it
   and layout invalidates.
7. **`dom_err` maps `DomError` to a `TypeError`** (:579-581).
   `append_child` / `insert_before` can return
   `DomError::HierarchyRequest` (`veyra-dom/src/node.rs:389-402`).
   M157 inherits that mapping — a hierarchy failure inside a
   mutation method surfaces as `TypeError`, same as `appendChild`
   today. Known deviation, not new; record it, don't fix it here.
8. **Plan correction — the "label" half is empty.**
   `HTMLLabelElement` has NO mutation methods in the IDL (only
   `htmlFor`, `control`, `labels`). M157 is table methods only.
   The chain item's name stays, the scope is tables.

## §2. Scope (12 methods, one file)

`HTMLTableElement`: `createCaption`, `deleteCaption`, `createTHead`,
`deleteTHead`, `createTFoot`, `deleteTFoot`, `createTBody`,
`insertRow(optional long index = -1)`, `deleteRow(long index)`.
`HTMLTableSectionElement` (`thead`/`tbody`/`tfoot`):
`insertRow(optional long index = -1)`, `deleteRow(long index)`.
`HTMLTableRowElement`: `insertCell(optional long index = -1)`,
`deleteCell(long index)`.

Out of scope: `caption` / `tHead` / `tFoot` setters (getter-only
since M154; the `tHead`/`tFoot` setters need a
`HierarchyRequestError` on a wrong-typed value — follow-up);
live `HTMLCollection` / `NodeList` (chain item 2 — the getters keep
returning fresh snapshot arrays, a re-read reflects the new tree);
`DOMException` constructor (chain item 19). Zero engine changes —
`bindings.rs` only, like M154.

## §3. Algorithms (live WHATWG HTML Standard, `tables.html`,
fetched 2026-11-30 18:49 UTC — implement these steps literally)

**`createCaption()`**: if a `caption` child exists return the first;
else create `caption`, insert as the FIRST node of the table, return it.
**`deleteCaption()`**: remove the first `caption` child, if any.

**`createTHead()`**: if a `thead` child exists return the first;
else create `thead`, insert immediately before the first element
child that is neither `caption` nor `colgroup`, if any, else at the
end; return it. **`deleteTHead()`**: remove the first `thead`, if any.

**`createTFoot()`**: if a `tfoot` child exists return the first;
else create `tfoot`, insert at the END; return it.
**`deleteTFoot()`**: remove the first `tfoot`, if any.

**`createTBody()`**: ALWAYS creates a new `tbody` (unlike
`createTHead`/`createTFoot`); insert immediately after the LAST
`tbody` child, if any, else at the end; return it.

**`insertRow(index = -1)`**:
1. `index < -1` or `index > rows.length` → `IndexSizeError`.
2. Create `tr`.
3. If `rows` is empty AND the table has no `tbody`: create `tbody`,
   append `tr` to it, append `tbody` to the table.
4. Else if `rows` is empty: append `tr` to the LAST `tbody`.
5. Else if `index == -1` or `index == rows.length`: append `tr` to
   the PARENT of the last `tr` in `rows`.
6. Else: insert `tr` immediately before `rows[index]`, same parent.
7. Return `tr`.

**`deleteRow(index)`**:
1. `index < -1` or `index >= rows.length` → `IndexSizeError`.
2. If `index == -1`: remove the last row, or do nothing if `rows`
   is empty (no throw).
3. Else: remove `rows[index]`.

**Section `insertRow(index = -1)`** (rows = the section's own rows):
range-check vs section `rows.length` → `IndexSizeError`; create
`tr`; if `index == -1` or `== rows.length` append to the section;
else insert before `rows[index]`; return it.
**Section `deleteRow(index)`**: range-check (`index < -1` or
`index >= rows.length` → `IndexSizeError`); if `-1` remove the last
row or do nothing if empty; else remove `rows[index]`.

**`insertCell(index = -1)`**: range-check vs `cells.length` →
`IndexSizeError`; create **`td`** (always `td`, never `th`); if
`index == -1` or `== cells.length` append to the `tr`; else insert
before `cells[index]`; return the `td`.
**`deleteCell(index)`**: range-check (`index < -1` or `index >=
cells.length` → `IndexSizeError`); if `-1` remove the last cell or
do nothing if empty; else remove `cells[index]`.

`rows` in the table algorithms is `table_rows()` (§1.3) — thead
rows first, then table/tbody rows, then tfoot rows, in tree order.
`insertRow` step 5/6 therefore keys off that ordering, not source
order. Mutation recording (§1.6): ONE `ChildList` record per
insertion into the live tree. The `insertRow` step-3 path appends
`tr` to a DETACHED `tbody` first — that append is unobservable
(Chrome does not report mutations on detached nodes); the single
record is the `tbody` append to the table (whose added node
contains the `tr`).

## §4. Gates

Two new scripts, M154 naming pattern (regression globs pick up
`playwright-*.mjs` / `puppeteer-*.mjs`, so regressions 185 → 187):

- `crates/veyra-devtools/tests/client/playwright-table-mutation.mjs`
  (CDP, Playwright 1.65.0)
- `crates/veyra-bidi/tests/client/puppeteer-table-mutation-bidi.mjs`
  (BiDi, Puppeteer 25.19.0)

Fixture (both): one table with `caption` + `colgroup` + `thead`
(1 row) + two `tbody` (2 rows each) + `tfoot` (1 row) + one bare
`tr` directly under `table` (parser keeps it — M154 §7), one empty
table, one table with an empty `tbody`. Checks (same numbering both
drivers; CDP adds an `outerHTML` oracle check at the end):

1. `insertRow()` default appends: returns `tr`, `rows.length` +1,
   `rowIndex` = old length, parent = `tfoot` (parent of last row).
2. `insertRow(0)` inserts before the first row (parent `thead`).
3. `insertRow(rows.length)` appends (parent of last row).
4. `insertRow(1.5)` truncates to 1 (no throw, row lands at 1).
5. `insertRow(-2)` throws, `e.name === "IndexSizeError"`.
6. `insertRow(rows.length + 1)` throws `IndexSizeError`.
7. `insertRow` on the empty table: creates `tbody` + `tr`
   (`tBodies.length` 0 → 1, `tr` inside it, `rows.length` 1).
8. `insertRow` on the table with an empty `tbody`: appends to that
   `tbody`, no new `tbody` created.
9. `deleteRow(-1)` deletes the last row.
10. `deleteRow(0)` deletes the first row.
11. `deleteRow(-2)` throws; `deleteRow(rows.length)` throws.
12. `deleteRow(0)` on the empty table throws; `deleteRow(-1)` on
    the empty table does NOTHING (no throw, `rows.length` stays 0).
13. `createTHead` returns the EXISTING `thead` (identity `===`).
14. `createTHead` on a table without one: inserts before the first
    non-`caption`/`colgroup` child (after `caption` + `colgroup`).
15. `deleteTHead` removes it; second `deleteTHead` is a no-op.
16. `createTFoot` returns existing (identity); on a table without
    one inserts at the end (last element child).
17. `deleteTFoot` removes it; second call no-op.
18. `createTBody` ALWAYS creates new: two calls → two `tbody`s,
    second immediately after the first.
19. `createCaption` returns existing (identity); on a table without
    one inserts as the FIRST node (`firstChild` is the caption).
20. `deleteCaption` removes it; second call no-op.
21. Section `insertRow`/`deleteRow` on a `tbody`: `insertRow()`
    appends inside that section only; `insertRow(0)` before its
    first row; `deleteRow(-1)` removes its last; out-of-range
    throws `IndexSizeError` (bounds are the SECTION's rows, not
    the table's — pin with a table whose section has 1 row while
    the table has 6).
22. Row `insertCell()`: appends a `td` (`tagName === "TD"` even
    when the row's other cells are `th`); `insertCell(0)` before
    the first cell; `insertCell(-2)` throws `IndexSizeError`.
23. Row `deleteCell(-1)` / `deleteCell(0)` / out-of-range throws /
    `deleteCell(-1)` on an empty row no-ops.
24. MutationObserver: an observer on the table (childList,
    subtree) fires for `insertRow` with `addedNodes` containing
    the new `tr`; and for the step-3 empty-table path fires ONCE
    with the `tbody` as the added node.
25. Getters track mutations: after 1–24, re-read `rows`,
    `rowIndex`, `sectionRowIndex`, `cells`, `cellIndex` reflect
    the new tree.
26. (CDP only) Oracle: `outerHTML` of the mutated fixture equals
    the expected serialization built by the script.

Negative control: run both gates against the preserved M156 parent
binary (`~/workspace/m156-logs-v/veyra-m156-debug`,
`ada0bd86…`) — expect **0/N** on both drivers: none of the 12
methods exist there (`typeof table.insertRow === "undefined"`).
Gate scripts must not use `nextElementSibling` (the M133 gap —
doesn't exist); use `body.children` order / explicit indexes like
M156 did. Engine-test trap (M133/M134/M151): declare with `var`,
not `const`, across `evaluate_js` steps in the same realm.

## §5. Unit tests (`veyra-js --lib`, module `table_label_tests`)

At least these, all in `bindings.rs`:

- `insert_row_empty_table_creates_tbody` (step 3: one `tbody`, `tr`
  inside it)
- `insert_row_empty_tbody_appends_without_new_tbody` (step 4)
- `insert_row_index_bounds_throw` (`-2`, `len + 1`)
- `insert_row_truncates_fractional_index` (1.5 → 1)
- `delete_row_minus_one_empty_table_noops` (no throw, len stays 0)
- `create_thead_position_after_caption_colgroup`
- `create_tbody_always_creates_new`
- `insert_cell_always_creates_td`
- `section_insert_row_scoped_to_section` (bounds = section rows)
- `delete_cell_minus_one_empty_row_noops`

## §6. Parent verification (what the parent will run)

Own `cargo build --offline` (debug + release) — shas must
reproduce the builder's exactly, binaries preserved in
`m157-logs/` + `m157-logs-v/` (the every-boundary rule). Own gate
runs on the restored binary; own negctl vs the M156 binary.
Battery (`run-battery.sh --no-fail-fast`, expect default/nodefault
1780 + N new unit tests, realtext + N, stub 66, TND 103/47,
fuzz 2000/2000, M11 ✓✓). Regressions 187/187, raw 16/16, Gate 3
23/23, probes 11/11 both + old 3/3, jscompat 80/0/0 both + 6/6,
`veyra-js --lib` 248 + N. Then §7 in
`docs/TABLE_MUTATION_EVALUATION.md` → wrap-up (ED §164, ARCH
§3.160, ROADMAP, COMPATIBILITY "Since M157" if behavior changed,
MEMORY.md, goal entry) → M157 DONE report → M158 (live
`HTMLCollection`/`NodeList`) starts immediately, chain-style.

## §7. Risks / known deviations

- `IndexSizeError` is thrown as a named `Error`, NOT a
  `DOMException` instance — Veyra has no `DOMException`
  constructor (chain item 19). The gate asserts `e.name` only,
  never `instanceof DOMException`.
- Hierarchy failures inside the methods surface as `TypeError`
  via `dom_err` (§1.7) — same as `appendChild` today.
- `table.rows` ordering (thead → table/tbody → tfoot) drives
  `insertRow` steps 5/6; a wrong order shows up as a wrong
  parent, not a wrong count — checks 1–3 pin the parent, not
  just the length.
- `createTBody` after the LAST `tbody` matters when a table has
  `tfoot` after its bodies: the new `tbody` goes after the last
  `tbody`, i.e. BEFORE the `tfoot`, not at the table end —
  check 18 pins this with a `tfoot` present.
- The `caption`/`tHead`/`tFoot` setters stay getter-only;
  `createTHead`/`createTFoot`/`createCaption` returning the
  existing element is identity (`===`), pinned by checks 13/16/19.
