# M154 PLAN — Table-structure IDL + label IDL (DOM follow-ups from M153 §5.2)

El picked B ("Lanjut B", 2026-11-30 20:06 WIB) after first tapping A (userContext bundle) on the re-run-5 close widget — B wins; the userContext bundle is deferred, not cancelled. M154 is the DOM milestone that closes both named M153 §5.2 gaps.

## §0. Scope (read-only Tier 1, `veyra-js` only unless the builder proves otherwise)

**Table structure** — all currently absent (0 hits in `crates/veyra-js/src` + `crates/veyra-engine-api/src`):
- `HTMLTableElement.rows`, `.caption`, `.tHead`, `.tFoot`, `.tBodies`
- `HTMLTableSectionElement.rows` (thead / tbody / tfoot)
- `HTMLTableRowElement.cells`, `.rowIndex`, `.sectionRowIndex`
- `HTMLTableCellElement.cellIndex`

**Label association** — all currently absent (0 hits); `<label>` is currently `HTMLUnknownElement` (no `HTMLLabelElement` row in the constructor table at `bindings.rs:2296-2332`):
- Add `("HTMLLabelElement", &["label"])` to the constructor table.
- `HTMLLabelElement.htmlFor` (reflects the `for` content attribute), `.control`
- `.labels` on every labelable element: `button`, `input` (except `type=hidden`), `meter`, `output`, `progress`, `select`, `textarea`. `<meter>` / `<output>` / `<progress>` have NO constructor rows today — add `HTMLMeterElement` / `HTMLOutputElement` / `HTMLProgressElement` (tags `meter` / `output` / `progress`) so `.labels` has a prototype to live on. No other IDL for those three in this milestone.

**Documented deviations (do NOT build the classes to avoid them):**
- `rows` / `cells` / `tBodies` / `.labels` return a **fresh plain JS array snapshot**, not a live `HTMLCollection` / `NodeList`. Veyra has no `NodeList` / `HTMLCollection` class at all — `querySelectorAll` already returns `JsArray` (`bindings.rs:3360`), so this follows the existing precedent. A re-read after a DOM change reflects the new tree; mutating the returned array does not touch the DOM.
- `.labels` is installed per labelable constructor, NOT on `HTMLElement` — a `div.labels` must stay `undefined`.

**Out of scope:** all mutation methods (`insertRow` / `deleteRow` / `createTHead` / `deleteTHead` / `createTBody` / `createCaption` / `deleteCaption` / `insertCell` / `deleteCell`, and the `tHead` / `tFoot` / `caption` setters); `NodeList` / `HTMLCollection` classes; shadow-DOM label association; `form` association; `meter` / `progress` / `output` value IDL beyond constructor existence.

## §1. Audit findings (parent, 2026-11-30 ~20:0x WIB)

- **Exact crash pin (verified from Playwright 1.65.0 `coreBundle.js`, not from the M153 note):** the TH implicit-role function does `closestCrossShadow(row, "table")` then `table.rows.length <= 1`. That is the ONLY `.rows` occurrence in the whole bundle; `.cells` / `cellIndex` / `rowIndex` occur **0 times** in the distiller. So the crash is exactly `table.rows === undefined` → `.length` throws `TypeError: cannot convert 'null' or 'undefined' to object`. The full IDL family in §0 is still in scope (real scripts and tools read it), but the gate's must-pass oracle is `table.rows.length` on a th-page.
- **Label crash pin (M153 §5.2, not re-probed):** the distiller resolves labels through `input.labels` / `label.control` / `label.htmlFor`, all `undefined` today, so a for/id- or wrapping-labelled textbox snapshots as unnamed.
- **Install pattern:** per-constructor `install_*_members(&proto, ctx, state)` functions, dispatched by the `match ctor` at `bindings.rs:2380` (`install_input_members`, `install_anchor_members`, `install_select_members`, …). Accessors via `define_accessor(&proto, "name", Some(get), Some(set), ctx)` — see `input.value` / `input.checked` at `:2656` / `:2678`. New fns: `install_table_members`, `install_table_section_members`, `install_table_row_members`, `install_table_cell_members`, `install_label_members`, plus one shared `install_labels_accessor` called from the seven labelable constructors' arms.
- **`Element.closest(selector)` exists (M36)** and the engine exposes children / attributes / tree traversal the builder needs; the builder resolves id lookup for `label.control` from the existing document traversal (no new engine API unless the eval justifies it — if an engine change proves necessary, keep it minimal and say so).
- **Gate pattern (proven):** local `http` fixture server on `127.0.0.1:0`, `page.goto`, NO `setContent` (broken — needs `document.write`). See `playwright-ax-tree.mjs:161-213,458`.

## §2. Spec (WHATWG HTML, live text — read before coding, cite line numbers in the eval)

- `HTMLTableElement.rows`: all `tr` elements that are descendants of the table, in tree order (thead/tbody/tfoot interleaved per document order — NOT grouped by section). `.caption`: first `caption` child element, else null. `.tHead`: first `thead` child, else null. `.tFoot`: first `tfoot` child, else null. `.tBodies`: `tbody` element children, in tree order.
- `HTMLTableSectionElement.rows`: `tr` element children of the section, in tree order.
- `HTMLTableRowElement.cells`: `th` + `td` element children, in tree order. `.rowIndex`: index of the row in its table's `rows` (−1 if the row has no table ancestor — e.g. a detached `tr`). `.sectionRowIndex`: index of the row in its section's `rows` (−1 if no section ancestor — a `tr` directly under `table` has `sectionRowIndex === -1`).
- `HTMLTableCellElement.cellIndex`: index of the cell in its row's `cells` (−1 if the cell has no `tr` ancestor).
- `HTMLLabelElement.htmlFor`: reflects the `for` content attribute (empty string when absent). `.control`: the first labelable descendant of the label in tree order; if none, the first element in the document (tree order) whose `id` equals `htmlFor` and which is labelable; else null. (Note: the spec's labelled-control algorithm checks descendants first, then the `for` target.)
- `.labels` (on labelable elements): all `label` elements in the document (tree order) that are labelled controls of this element — explicit (`label[for]` matching this element's `id`) plus implicit (this element is a descendant of the label). `input[type=hidden]` is NOT labelable: `.labels` is `undefined` on it (no accessor installed — the getter must not exist, not return an empty array). An element with no `id` can still be labelled implicitly (wrapping label).

## §3. Implementation

1. `crates/veyra-js/src/bindings.rs` (expected-only file):
   - Constructor table: add `("HTMLLabelElement", &["label"])`, `("HTMLMeterElement", &["meter"])`, `("HTMLOutputElement", &["output"])`, `("HTMLProgressElement", &["progress"])`.
   - `install_table_members`: getters `rows`, `caption`, `tHead`, `tFoot`, `tBodies` on `HTMLTableElement.prototype`.
   - `install_table_section_members`: getter `rows` on `HTMLTableSectionElement.prototype`.
   - `install_table_row_members`: getters `cells`, `rowIndex`, `sectionRowIndex` on `HTMLTableRowElement.prototype`.
   - `install_table_cell_members`: getter `cellIndex` on `HTMLTableCellElement.prototype`.
   - `install_label_members`: accessors `htmlFor` (get/set, reflects `for`), `control` (getter-only) on `HTMLLabelElement.prototype`.
   - Shared `labels` getter installed on `HTMLButtonElement`, `HTMLInputElement` (guard: `type=hidden` → no accessor effect; simplest correct shape: the getter exists on the prototype but returns `undefined` for hidden inputs — NO, see §3.1), `HTMLMeterElement`, `HTMLOutputElement`, `HTMLProgressElement`, `HTMLSelectElement`, `HTMLTextAreaElement` prototypes.
   - `rows` / `cells` / `tBodies` / `.labels` build the snapshot with `JsArray::from_iter` of element wrappers (same construction as `querySelectorAll`).
2. Unit tests in `veyra-js --lib` (new module or alongside the DOM tests — builder's choice, name them in the eval): table rows order incl. thead/tbody/tfoot interleave, rowIndex/sectionRowIndex/cellIndex incl. the −1 cases, label control explicit/implicit/null, labels explicit/implicit/multiple/empty, hidden input.
3. No engine (`veyra-engine-api` / `veyra-core` / `veyra-net`) changes expected. If one proves necessary, it is a plan deviation — flag it in the handoff, don't silently widen.

### §3.1 The `type=hidden` shape (decide before coding, do not guess in the eval)

Per spec, `input[type=hidden]` is not labelable, so `.labels` must not exist on it. Two shapes are possible: (a) no accessor on the prototype for hidden inputs — impossible, prototypes are per-constructor, not per-type; (b) the getter exists but returns `undefined` for hidden inputs. (b) is the only implementable shape and matches how Veyra already handles per-type absence elsewhere (e.g. `input.value` returns `undefined` for non-input elements). The gate pins (b) explicitly: `hidden.labels === undefined`, and documents it as a known deviation from the spec's "no property" shape.

## §4. Gates (new scripts, both client dirs — copy the ax-gate shape)

- `crates/veyra-devtools/tests/client/playwright-table-label-idl.mjs` (CDP, Playwright 1.65.0) and `crates/veyra-bidi/tests/client/puppeteer-table-label-idl.mjs` (BiDi, Puppeteer 25.19.0). Local fixture server, `page.goto`, named checks, one JSON summary line `{"ok":true,"passed":N,"failed":[]}`.
- **Table checks (~14):** rows length + order on a mixed thead/tbody/tfoot table (interleave per document order); rows on a td-only table; rows on a table with no rows (empty array, not undefined); caption / tHead / tFoot / tBodies (incl. absent → null / empty); section rows per thead/tbody/tfoot; row.cells (th+td order); rowIndex (incl. second tbody); sectionRowIndex (incl. −1 for a tr directly under table); cellIndex (th and td, incl. −1 for a detached cell); snapshot semantics (mutating the returned array doesn't change the DOM; re-read after appending a row reflects it).
- **Label checks (~12):** htmlFor reflect (get + set updates the `for` attribute); control explicit (`for=id`); control implicit (wrapping); control null (no match / `for` points at a non-labelable element); control prefers the first labelable descendant over the `for` target; labels explicit + implicit + multiple labels on one control (tree order); labels empty array for an unlabelled control; `hidden.labels === undefined`; labels on button / select / textarea; `label instanceof HTMLLabelElement`, `meter/output/progress instanceof` their constructors.
- **Oracle (CDP script only):** `page.ariaSnapshot()` on a th-page — must NOT throw, must contain a `columnheader`; and on a page with a for-labelled + a wrapping-labelled textbox — both textboxes named. Re-run the M153 `/oracle` page as a regression pin inside the same script.
- **Negctl:** run both new gate scripts against the preserved M153 parent binary (`~/workspace/m153-logs-v/veyra-m153-debug`, sha `4262c2dd…` verified before the swap; restore the M154 binary with `cmp` + sha after). Expected: every new check fails (`rows` / `labels` / `control` / `htmlFor` all `undefined`, `label` is `HTMLUnknownElement`, ariaSnapshot throws on the th-page).

## §5. Verification baselines (M153, parent-verified — the numbers the parent re-checks)

Battery **1761/1781/1761/66**, TND **103/47**, fuzz **2000/2000**, M11 ✓✓, cross-check **5472**; regressions **180/180 effective** (new gate scripts join via the globs → 182); raw **16/16**; Gate 3 **23/23**; probes modern **11/11 both**, old **3/3 effective**; jscompat **80/0/0 both + 6/6**; `veyra-js --lib` **242/242**, `veyra-engine-api --lib` **39/39**; CDP **91 methods / 16 domains** (corrected 2026-11-30 — 106 strings − 15 events), BiDi **39 arms**. Pins: puppeteer-core **25.19.0**, playwright-core **1.65.0**, Boa **0.22.0**. Expected deltas: battery +unit tests, regressions +2 scripts, `veyra-js --lib` +new tests, everything else identical.

## §6. Risks / notes

- The `rows` tree-order rule (interleaved, not grouped by section) is the easiest thing to get wrong — the gate's mixed-table check pins it.
- `rowIndex` for a row inside a `thead` counts against the whole table's rows, not the section — the gate pins it with a second-tbody case.
- The distiller reads ONLY `table.rows.length` — if the full family slips, the oracle still passes; the gate's per-property checks are what enforce the rest. Do not let a green oracle hide a half-built family.
- Sha non-reproduction (M153): the parent's forced rebuild may again differ from the builder's — behavioral equivalence (full gate on both binaries) is the check; the parent's binary is canonical and is preserved in `m154-logs-v/` at the boundary.
- VM restarts kill background work: keep logs in `~/workspace/m154-logs/` (builder) / `~/workspace/m154-logs-v/` (parent), never /tmp; copy ALL suite drivers per milestone and update `L=` in every one FIRST.
