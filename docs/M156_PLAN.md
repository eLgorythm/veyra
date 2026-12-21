# M156 PLAN — Parser drops a `<tr>` after a nested-table cell

## §0. Status

- **Source:** M154 §5.3 / §7.4 finding, parent-probe-confirmed (2026-11-30):
  mid-table nested shape — outer `rows` = only `o1` (len 1); the `o2`
  element is GONE from the tree; its text `second` is foster-parented
  BEFORE the `<table>` (`bodyText "secondinner"`, `bodyHTML` starting
  `second<table id="t">…`). The inner table itself parses fine (1 row).
  Pre-existing parser gap, NOT a `table.rows` bug (M154's `table.rows`
  is correct on the parsed tree).
- **Scope:** ONE file, `crates/veyra-html/src/tree_builder.rs`
  (plus gate scripts + unit tests). No engine, no IDL, no protocol
  change.

## §1. Parent audit pins (verified from code 2026-12-01)

Fixture (M154 probe shape):

```html
<table id="t"><tr><td>o1</td></tr><tr><td><table id="inner"><tr><td>inner</td></tr></table></td></tr><tr><td>second</td></tr></table>
```

Traced token by token through `tree_builder.rs`:

1. The inner `<table>` is pushed from `in_cell` → `in_body` ("table"
   arm), mode becomes `InTable`. Stack:
   `[html, body, table(t), tbody, tr, td, table(inner)]`.
2. Inner rows parse in `InTable` / `InRow` / `InCell`. After the
   inner `</tr>`, mode is `InTableBody`, stack ends
   `[…, td, table(inner), tbody(inner)]`.
3. The inner `</table>` falls through `in_table_body` → `in_table`.
   The `table` end-tag arm (`fn in_table`, `Token::EndTag`) does
   `pop_until(&["table"])` — correct, pops the inner table — then
   hard-sets `self.mode = Mode::InBody`.
   **This is the bug.** WHATWG "in table" `</table>` says: pop
   elements until a `table` element has been popped, then **reset
   the insertion mode appropriately**. `reset_insertion_mode()`
   (:937) already exists and would return `InCell` here (stack top
   is the outer `td`). The same deviation exists in the nested-
   `<table>` **start-tag** arm of `in_table` (pop + `mode = InBody`
   + reprocess) — same WHATWG step, fix it too.
4. With mode wrongly `InBody`, the outer `</td>` and `</tr>` hit
   `in_body`'s "any other end tag" rule (:2027) and pop the outer
   cell/row (both in default scope). Stack now ends at the outer
   `tbody`, mode still `InBody`.
5. The o2 `<tr>` and `<td>` are ignored as "table structure in
   body" (`in_body` start-tag arm, diagnosed). The `o2` elements
   never get created.
6. The text `second` hits `insert_text`, which foster-parents
   whenever `in_table_context()` is true (:730 — stack top is
   `tbody`, a table context) — so it lands before the outer
   `<table>`, exactly as the probe observed.

### §1.1 The fix (one line, twice)

In `fn in_table`, replace `self.mode = Mode::InBody` with
`self.reset_insertion_mode()` in BOTH arms:

- the `table` **end-tag** arm (pop, clear formatting to marker,
  reset — do NOT reprocess; the token is consumed);
- the `table` **start-tag** arm (pop, clear formatting to marker,
  reset, THEN reprocess the token — the reprocess stays).

`reset_insertion_mode()` returns the right mode for every stack
top: `td`/`th` → `InCell`, `tr` → `InRow`, `tbody`/`thead`/`tfoot`
→ `InTableBody`, `caption` → `InCaption`, `colgroup`/`table` →
`InTable`, `body` → `InBody` (top-level table close still lands in
body, unchanged behavior), `html` → `BeforeHead`, fragment case
handled via `fragment_context`.

### §1.2 Audit the rest of the table modes for the same deviation

Grep every `Mode::InBody` assignment in `tree_builder.rs` and
check each against the WHATWG step it implements. Known-correct
ones to leave alone: `in_cell` / `in_caption` arms that set the
mode explicitly after a scoped pop (their WHATWG steps name the
mode), and `reset_insertion_mode()`'s own fallback. Only the two
`in_table` arms above are the deviation — if the grep finds a
third, adjudicate it from the live WHATWG text before touching it
and record the verdict in the eval.

### §1.3 What must NOT change

- `pop_until(&["table"])` semantics (pops to the innermost table
  — correct).
- `clear_formatting_to_marker()` after the pop (stays).
- The `has_in_scope(&["table"], Scope::Table)` guards (stay).
- Foster parenting itself (`insert_text` / `foster_parent_target`)
  — it is correct; it only fired wrongly because the mode was wrong.
- No other insertion mode, no tokenizer change, no DOM/IDL change.

## §2. Spec (WHATWG HTML, tree construction)

- "In table" insertion mode, `table` end tag: "If the Document is
  not in quirks mode, and the stack of open elements has a `table`
  element in table scope, then pop elements until a `table` element
  has been popped from the stack of open elements. Reset the
  insertion mode appropriately." (Veyra is not in quirks mode for
  this path; the guard already checks table scope.)
- "In table" insertion mode, `table` start tag: same pop + reset,
  then reprocess the token.
- "Reset the insertion mode appropriately": walk the stack from the
  top; first matching node decides (`td`/`th` → in cell, `tr` → in
  row, `tbody`/`thead`/`tfoot` → in table body, `caption` → in
  caption, `colgroup` → in table, `table` → in table, `template`
  → in template, `select` → in select, `body` → in body). This is
  exactly `reset_insertion_mode()` (:937) — reuse it, do not
  re-implement it.

## §3. Gate (new, CDP + BiDi, joins the regression globs)

Two new scripts, same shape as M154's
(`playwright-table-label.mjs` / `puppeteer-table-label-bidi.mjs`):
loopback fixture over `http://127.0.0.1:0`, `page.goto`, one JSON
summary line, exit 0 iff all checks pass. Join the globs
(`playwright-*.mjs` / `puppeteer-*.mjs`) → regressions 183 → 185.

Checks (all must pass on the new binary, fail on the old one
except where noted):

1. **Mid-table nested (the probe shape):** outer `table.rows`
   length = 2; `rows[1].cells[0].textContent` = `"second"`; the
   `o2` cell EXISTS in the tree; `document.body` has NO leading
   text node before the table (no foster-parented `"second"`).
2. **Nested table in the LAST outer row** (the M154 fixture shape):
   still parses correctly — outer rows = 2, inner table = 1 row.
   (Regression pin for the M154 workaround shape.)
3. **Nested table in the FIRST outer row:** outer rows = 2, inner
   table intact, second row's text in place.
4. **Top-level table close still lands in body:** a plain
   `<table><tr><td>x</td></tr></table><p>after</p>` parses with the
   `<p>` as a body child after the table (pins that
   `reset_insertion_mode()` → `InBody` for a top-level close).
5. **Nested `<table>` start tag in table context** (the second arm):
   `<table><tr><td>a</td></tr><table><tr><td>b</td></tr></table>`
   — the stray second `<table>` closes the first (per WHATWG "in
   table" start-tag rule) and its row parses as a new top-level
   table's row; assert the first table has 1 row and a second
   `<table>` exists in the body. (Pins the start-tag arm fix; if
   the live WHATWG text says otherwise for this exact shape, the
   gate follows the text and the eval records the correction.)
6. **WPT tree-construction suite:** run the repo's WPT corpus
   before/after. The count must NOT drop below the M154 baseline
   (**77.8%, 1,316/1,692**). If it rises, record the new count in
   the eval (a rise is expected — this fix is a real tree-
   construction correction, not a gate-only change).

Negctl: the gate vs the preserved M155 parent binary must score
**0 on checks 1, 3, 5** (the fixed behavior) and pass checks 2, 4
(they already worked). If any of 1/3/5 passes on the old binary,
the check is vacuous — strengthen it before counting the gate.

## §4. Unit tests (`veyra-html`)

Follow the existing test at `tree_builder.rs:2662`
(`foster_parenting_moves_text_before_table`) for the parse helper
shape. New tests:

- `nested_table_mid_row_keeps_following_row`: parse the §1
  fixture; assert outer rows = 2, second cell text `"second"`,
  no text child of body before the table.
- `nested_table_last_row_still_parses`: the M154 fixture shape.
- `nested_table_first_row_keeps_following_row`.
- `top_level_table_close_returns_to_body`.
- `nested_table_start_tag_closes_current_table` (check 5 shape).

All tests assert on the parsed tree (structure + text placement),
not on gate output.

## §5. Verification the parent will run

Own builds (debug + release, sha compare), own gate runs (CDP +
BiDi), own negctl vs the preserved M155 parent binary
(`~/workspace/m155-logs-v/veyra-m155-debug`, sha `b842c94c…`),
battery, regressions (185), raw 16/16, Gate 3 23/23, probes 11/11
both + old 3/3, jscompat 80/0/0 both + 6/6, WPT count check (§3.6).

## §6. Risks

- `reset_insertion_mode()` on a stack whose top is `html` returns
  `BeforeHead` — only reachable if the whole document stack was
  popped, which the `has_in_scope` guard prevents. The gate's
  check 4 pins the normal top-level path.
- The start-tag arm reprocesses the token after the reset — the
  reset must happen BEFORE the reprocess (order matters: the
  reprocessed `<table>` is handled by the mode the reset landed
  in). The end-tag arm must NOT reprocess.
- If the WPT count drops anywhere, the fix is wrong — revert and
  re-audit, never adjust the WPT baseline.
