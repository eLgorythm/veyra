# M153 — Accessibility tree evaluation: CDP `Accessibility` domain (Tier 1)

Builder evaluation, 2026-11-30. §§0–6 are the builder's record; §7 is the
parent's independent verification and verdict (left blank here).

## §0. Summary

M153 adds a real accessibility tree to Veyra: a new CDP `Accessibility`
domain with 8 methods (CDP **83 → 91 methods, 15 → 16 domains**), built
from the DOM plus computed style — no geometry, no events, Tier 1. The
tree is rebuilt statelessly on every call; the `AXNodeId`s are per-build
counters assigned in document order, and the rebuild is deterministic
for an unchanged document, so an id handed out by one call still
resolves in the next (that is what `getChildAXNodes` relies on).

What shipped:

1. **The tree builder** (`crates/veyra-engine-api/src/ax.rs`, new):
   AccName 1.2 name computation (steps 2A–2I + placeholder), HTML-AAM
   implicit roles, description precedence, Tier 1 properties
   (disabled/checked/selected/expanded/pressed/level/required/
   readonly/invalid/multiline/focusable/focused/live/atomic/
   relevant/value), pruning (display:none omitted, visibility:hidden
   and aria-hidden ignored with reasons, presentation/none promoted,
   empty-alt img ignored, uninteresting generics dropped), and
   `StaticText` nodes for text runs (matching Chrome).
2. **CDP wiring** (`crates/veyra-devtools/src/server.rs`,
   `actor.rs`): `enable`/`disable` (session flag, enforced for the
   three methods the live protocol text says require it),
   `getPartialAXTree`, `getFullAXTree`, `getRootAXNode`,
   `getAXNodeAndAncestors`, `getChildAXNodes`, `queryAXTree`.
3. **One new gate** (`crates/veyra-devtools/tests/client/
   playwright-ax-tree.mjs`, CDP-only): **44/44** (37 named checks;
   the enable checks record twice — Playwright for the success
   paths, raw WS for the -32602 codes, per the M150 rule).
4. **New tests**: 30 engine-api unit tests (`ax.rs`, hermetic
   hand-built DOM trees) + 1 devtools integration test
   (`ax_get_partial_tree_all_three_ids`).

Gate 1: ax-tree **44/44**. Negctl is a REAL re-run against the
preserved M152 binary (§3): **2/44** pass — check 13 (display:none
omission) passes vacuously (absence is trivially true with no tree
at all) and check 37 (the ariaSnapshot oracle) passes by design
(it needs no engine work); the other 42 fail, 41 of them with
`Method not found` (-32601) and the enable-gate probes with the
wrong code/message. All suites match the M152 baselines (§6):
battery 1761/1781/1761-effective/66 (TND 103/47, failed set
identical to M152), regressions 180/180, raw 16/16, Gate 3 23/23,
probes modern 11/11 both, old 3/3, jscompat 80/0/0 both + 6/6,
`veyra-js --lib` 242/242.

Binaries (preserved at `~/workspace/m153-logs/`):
- debug `e6cfd61aa6199466e76962f27641a54b54c63d51595297dea7fc6aaf97f22250`
- release `df22eb64091702579cbaa56de80831700b76f2250a9f1517bbf037770b644879`

## §1. What changed (code)

### `crates/veyra-js/src/runtime.rs`
- `BoaRuntime::active_element_node()` (+9 lines, after `focus_node`):
  a `pub fn` returning the cloned `HostState.shared.active_element`
  (the same value `document.activeElement` reads). No new state.
  This is the `focused` property's source; the plan §3.1 anticipated
  reusing `activeElement`, and the §5 always-false fallback was NOT
  needed.
- **Fix found by the battery (2026-11-30)**: the method lived in the
  `#[cfg(feature = "js")]` impl block, so the true-nodefault build
  failed to compile (`active_element_node` not found). Added the
  no-op stub twin (`-> None`) next to `focus_node`'s stub in the
  non-js impl block — the exact M126 pattern. The `focused`
  property is then always false without JS, as the plan §5 already
  allowed. No engine behavior changed in the default build.

### `crates/veyra-engine-api/src/dom.rs`
- Two one-word visibility changes, no behavior change:
  `dom_document()` and `dom_resolve_target()` are now `pub(crate)`
  (the AX builder needs the document root and the same three-id
  resolution the DOM arms use).

### `crates/veyra-engine-api/src/lib.rs`
- `mod ax;` (one line).

### `crates/veyra-engine-api/src/ax.rs` (new, ~1100 lines + tests)
- `AxValue` (CDP `AXValue` shapes: string/number/boolean/integer/
  tristate-as-string/token/tokenList/role) and `AxNode` (flat vec,
  indices for parent/children, `dropped` flag for pruned nodes) with
  `to_json` producing the Chrome-shaped node
  (`nodeId`/`backendDOMNodeId`/`role`/`name`/`description`/`value`/
  `properties`/`ignored`/`ignoredReasons`/`parentId`/`childIds`).
- `build_ax_tree(document_root, ctx)`: the root node is `RootWebArea`
  named after `<title>`; `<html>` is not a node (its children attach
  to the root); `<head>`/`<title>`/`<script>`/`<style>`/`<meta>`/
  `<link>`/`<base>`/`<noscript>`/`<template>` never reach the tree.
- Role resolution: explicit role (first recognized token wins,
  `image` → `img`), else the HTML-AAM implicit table (§2.2) with
  context rules (footer/header sectioning ancestors, `td` gridcell
  under grid/treegrid, `th` scope/first-row, form/section named-only,
  select multiple/size>1 → listbox).
- Name computation: AccName 1.2 §4.1 steps 2A–2I (§2.3) + the
  HTML-AAM placeholder step after `title` (§2.4); description
  precedence per AccName §4.2 (§2.5).
- Properties (§2.6) and pruning (§2.7). The `AxContext` trait
  (`style_for`/`backend_id_for`/`focused`) keeps the builder
  hermetic for unit tests; `Engine` implements it with
  `computed_style_for` (cached lookup), `dom_registry.id_for`,
  and the new `active_element_node` accessor.
- Engine entry points: `ax_get_full_tree(depth)`,
  `ax_get_partial_tree(node ids, fetch_relatives)`,
  `ax_get_root_node()`, `ax_get_node_and_ancestors(node ids)`,
  `ax_get_child_nodes(ax_id)`, `ax_query_tree(node ids, name, role)`.

### `crates/veyra-devtools/src/actor.rs`
- Six `EngineCommand` variants (`AxGetPartialTree`,
  `AxGetFullTree`, `AxGetRootNode`, `AxGetNodeAndAncestors`,
  `AxGetChildNodes`, `AxQueryTree`), six async methods, six dispatch
  arms — all following the `DomDescribeNode` pattern exactly
  (`switch_to_tab` → engine call → `reply.send`).

### `crates/veyra-devtools/src/server.rs`
- `Session.ax_enabled: bool` (default false) + eight dispatch arms.
  The three enable-gated methods check `require_ax_enabled`
  (error -32602, Veyra's own message) before the actor call; the
  other three query methods work without `enable()`, per the live
  protocol text. `getPartialAXTree` parses ids with the new `ax_ids`
  helper (no "exactly one" requirement — no ids = the document
  root); `queryAXTree`/`getAXNodeAndAncestors` reuse `dom_ids`
  (exactly one required — the protocol description requires a node
  for `queryAXTree`).

## §2. Live spec texts read before coding (plan §2)

All read 2026-11-30, before any implementation. The plan's §2
checklist is satisfied in full; the texts forced the corrections
in §4 (each with its section number).

### §2.1 `browser_protocol.json` — Accessibility domain (master, version 1.3)
Read 2026-11-30 ~07:11 UTC, cross-checked against the bundled
`devtools-protocol` 0.0.1724436 `protocol.d.ts` (both agree).
- **8 commands exist**: `enable`, `disable`, `getPartialAXTree`,
  `getFullAXTree`, `getRootAXNode`, `getAXNodeAndAncestors`,
  `getChildAXNodes`, `queryAXTree`. **There is no `queryAXObject`**
  (§4.1) and the plan omitted `getRootAXNode` +
  `getAXNodeAndAncestors` (§4.2).
- `enable`: "causes `AXNodeId`s to remain consistent between method
  calls."
- `getPartialAXTree.fetchRelatives`: "Defaults to true" (§4.3).
- "Requires `enable()` to have been called previously" is stated
  for `getRootAXNode`, `getAXNodeAndAncestors`, `getChildAXNodes`
  — and NOT for `getPartialAXTree` / `getFullAXTree` / `queryAXTree`
  (§4.4).
- `queryAXTree`: "Query a DOM node's accessibility subtree for
  accessible name and role… If no DOM node is specified, or the DOM
  node does not exist, the command returns an error. If neither
  `accessibleName` or `role` is specified, it returns all the
  accessibility nodes in the subtree." Returns include ignored
  nodes.
- Types match the bundled d.ts exactly (`AXNodeId`, `AXValueType`
  enum, `AXPropertyName` enum including the `"noode"` typo, `AXNode`
  fields).

### §2.2 WAI-ARIA 1.2 §5.2.8.4/§5.2.8.5/§5.2.8.6 (Recommendation 06 June 2023)
- Name-from-content roles (§5.2.8.5): button, cell, checkbox,
  columnheader, gridcell, heading, link, menuitem,
  menuitemcheckbox, menuitemradio, option, radio, row, rowheader,
  sectionhead, switch, tab, tooltip, treeitem (§4.5 — the plan
  list was wrong).
- All roles support name-from-author except `presentation` and
  `none` (§5.2.8.4).
- Name-prohibited roles (§5.2.8.6): caption, code, deletion,
  emphasis, generic, insertion, paragraph, presentation, strong,
  subscript, superscript, time.

### §2.3 Accessible Name and Description Computation 1.2, §4.1/§4.2 (Working Draft)
Implemented steps, with section numbers:
- **Step 1** (root role prohibits naming → ""): `accessible_name`
  returns "" for the §5.2.8.6 roles before computing anything.
- **Step 2A** (Hidden Not Referenced): hidden = `display:none`,
  `visibility:hidden|collapse`, `aria-hidden=true`; hidden nodes
  return "" UNLESS traversed via labelledby/describedby or native
  label traversal. Applied to descendants during 2F recursion, not
  to the root of the computation (an aria-hidden node's own name is
  still computed — the tree marks it ignored, and Chrome shows the
  name on ignored nodes).
- **Step 2B** (LabelledBy): IDREFs in attribute order, each
  computed from step 2 with the hidden exemption, space-joined;
  the `visited` set breaks cycles.
- **Step 2C** (Embedded Control): textbox → value; combobox/
  listbox → chosen option; range → aria-valuetext / aria-valuenow /
  host attr. Applies ONLY when the control is consulted as part of
  ANOTHER element's name — a textbox's own name is not its value
  (Chrome reports an empty name for an unlabeled textbox and
  exposes the text through the `value` property instead).
- **Step 2D** (AriaLabel): non-empty after trim; ignored for
  embedded controls inside name-from-content recursion.
- **Step 2E** (Host Language Label): alt, label, etc., unless
  presentational — the per-element rules live in `host_label`
  (img alt/title/figcaption, input button value/defaults,
  label association, fieldset legend, figure figcaption, table
  caption, optgroup label).
- **Step 2F** (Name From Content): roles that allow it, or nodes
  referenced by labelledby/describedby, or native text
  alternatives; each node consulted once. `::before`/`::after`/
  `::marker` generated content is NOT included — Veyra has none
  (documented deviation, §5.1).
- **Step 2G** (Text Node) / **Step 2H** (Recursive Name From
  Content): subsumed by the 2F recursion (a text child returns its
  text; an element child is consulted via steps 2B–2I).
- **Step 2I** (Tooltip): `title`, last resort.
- Flat-string rule: CR/LF/tab/FF → single space, multiple spaces
  collapse (`normalize`, applied at every entry point).
- **§4.2 description precedence**: aria-describedby →
  aria-description → host-language features (only if not already
  used for the name) → title (only if not used for the name).

### §2.4 HTML-AAM 1.0 (Working Draft)
- `img` named → `image`/`img` role (ARIA 1.3 prefers `image` as a
  synonym; the builder reports `"img"`, the string Chrome's CDP
  reports — §5.1). `img` with alt trimmed empty → `none`/
  `presentation`, no name — UNLESS named via another valid
  mechanism (aria-label/labelledby) → implicit `image` role.
  `img` name steps: 1. aria-label/labelledby → 2. `alt` (even
  empty) → 3. no `alt` → `title` → 4. figcaption fallback (figure
  with only figcaption) → 5. no name (§4.6 — the plan's "img
  without alt → presentation" was wrong for the no-alt case).
- `a`: aria → subtree → title. `area`: aria → alt → title.
  Generic elements (abbr, b, etc.): aria → title → none.
- Description precedence: 1. aria-describedby/aria-description →
  2. table caption / summary subtree / input button value (if not
  used as name) → 3. title (if not used as name) → 4. none.
- `html` → role `document`, `body` → `generic` (changelog
  02-Nov-2021 — the plan table omits both rows; the builder does
  NOT emit an `<html>` node at all, §5.1, and emits `body` as a
  plain `generic`).
- Minimum-role concept noted (an element with no implicit role but
  with role-requiring attributes gets a minimum role) — not needed
  in Tier 1 (no such attributes are read).
- **Placeholder** (input/textarea name step, after `title` —
  the plan §3.3 order): implemented as the last step in
  `text_alternative`, after 2I.

### §2.5 WebDriver BiDi — `locateNodes` accessibility (stretch, §4b — NOT done)
- MDN + BiDi spec search: "Finds nodes with a matching accessible
  `role`, `name`, or both"; the value object must contain at least
  one of `name`/`role`; `ignoreCase`/`matchType` are innerText-only
  (not available for accessibility). The spec algorithm delegates
  to "match a selector" — the exact matching semantics (exact vs
  substring name match, case handling) were NOT pinned by any live
  text I could reach. Per the plan §4b condition (implement ONLY
  if the text pins the semantics), the BiDi `accessibility` locator
  stays rejected (`bidi_nodes.rs:522`) — first follow-up (§5.2).

## §3. Gates

New gate `crates/veyra-devtools/tests/client/playwright-ax-tree.mjs`
(CDP-only, Playwright 1.65.0): **44/44** (37 named checks; the
three enable checks record twice — Playwright for the success
paths, raw WS for the -32602 codes, per the M150 rule — and the
bogus-id check records once more, so the log holds 44 entries).

Fixture (loopback HTTP server in the script): title "AX Fixture";
h1/h2; button aria-label="Save it"; label-for + aria-label
textboxes; link; nav; disabled button; checked checkbox in a
wrapping label; img with/without alt; display:none, visibility:
hidden, aria-hidden, and presentation subtrees; select; range
slider; expanded div-button; paragraph; list; captioned table;
required textarea with placeholder; tabindex div; required input;
aria-describedby div. A second page (`/oracle`, th-free — see §5.2)
carries the ariaSnapshot oracle.

Per-check results (all PASS on the M153 debug binary):
- (1) root RootWebArea, name "AX Fixture". (2) h1 level 1.
  (3) h2 level 2. (4) button "Save it". (5) textbox "Name"
  (label for=), value "". (6) textbox "Email". (7) link "Go".
  (8) navigation. (9) disabled:true. (10) checkbox checked
  tristate "true". (11) img "Logo". (12) empty-alt img ignored
  `emptyAlt`. (13) display:none button absent. (14) visibility:
  hidden button ignored `notVisible`. (15) aria-hidden div
  `ariaHiddenElement`, button `ariaHiddenSubtree`. (16) presentation
  div absent, button promoted. (17) combobox value "Banana",
  option selected true/false. (18) slider value 42 (number).
  (19) expanded:true. (20) StaticText "Hello" under generic p.
  (21) list + 2 listitems, names "". (22) table "Data". (23)
  textarea required+multiline, name "Notes". (24) tabindex div
  focusable. (25) required textbox. (26) description "More info".
  (27) depth 0 → root only.
- (28/29/30) getPartialAXTree by nodeId / backendNodeId /
  objectId (fetchRelatives:false) → button "Save it" + its
  StaticText, 2 nodes each. (31) fetchRelatives:false → 2 nodes.
  (32) fetchRelatives default (true) → 29 nodes (subtree +
  ancestors + siblings).
- (33) getRootAXNode without enable → "not enabled" message
  (Playwright) and code -32602 (raw WS); after enable → root;
  after disable → error again. (34) getChildAXNodes without
  enable → message + code -32602; after enable → 1 child (body
  generic); bogus id → -32602. (35) getAXNodeAndAncestors
  without enable → message + code -32602; after enable → chain
  `button>generic>RootWebArea`.
- (36) queryAXTree role=button → 6 (Save it, Off, Vis btn, Shh
  btn, Inner btn, Menu — the visibility:hidden one is in the tree
  as ignored; Hidden btn is omitted); name="Save it" → 1; no
  filter → 65 nodes = the full tree.
- (37) ariaSnapshot oracle on /oracle: heading "Welcome",
  button "Save it", textbox "Name", link "Go" all present.

Full tree size on the fixture: 65 nodes.

## §4. Corrections on the record

Seven plan corrections, all forced by the live texts in §2 and
verified by the gate (not by assertion):

### §4.1 `queryAXObject` does not exist — the method is `queryAXTree`
The plan §2 (and §1) names the eighth command `queryAXObject`.
Live `browser_protocol.json` (master, v1.3) has no such command;
the bundled `devtools-protocol` 0.0.1724436 confirms
`QueryAXTreeRequest` (`protocol.d.ts:3096`). Implemented
`queryAXTree` (exact, case-sensitive role/name match — the
protocol text does not pin the match rule; exact match is the
Blink reading, recorded in §5.1).

### §4.2 The plan omitted `getRootAXNode` and `getAXNodeAndAncestors`
Both exist in the live JSON and the bundled d.ts
(`GetRootAXNodeRequest`:3052, `GetAXNodeAndAncestorsRequest`:3064).
Implemented both → **8 new arms, CDP 83 → 91** (not 90 as the plan
said), domains 15 → 16.

### §4.3 `fetchRelatives` defaults to true, not false
Live text: "Defaults to true". The plan said default false.
Implemented default true; `false` = node + full subtree only.

### §4.4 The enable requirement applies to three methods, not zero/four
Live JSON: `getRootAXNode`, `getAXNodeAndAncestors`,
`getChildAXNodes` state "Requires `enable()` to have been called
previously"; the other three do not. The plan's "four query
methods work WITHOUT enable" was wrong for `getChildAXNodes`.
Enforced with -32602 + Veyra's own message
("Accessibility domain is not enabled: call Accessibility.enable
first"), gated both via Playwright (message) and raw WS (code).

### §4.5 The name-from-content role list (WAI-ARIA 1.2 §5.2.8.5)
The plan §3.3 list included `listitem` and `term` (neither is
name-from-content) and omitted `checkbox`, `gridcell`, the
`menuitem` family, `radio`, `row`, `sectionhead`, `switch`, `tab`,
`tooltip`, `treeitem`. Implemented the Recommendation's list
verbatim (§2.2). Gate check 21 pins the consequence: listitem
names are "" (the text is a StaticText child instead).

### §4.6 `img` without `alt` is NOT presentational
The plan's table said "img without alt → presentation". Per
HTML-AAM §2.4, only alt="" (present, empty) is presentational;
no `alt` at all falls through to `title` → figcaption → no name,
with role `img`. Implemented that way; gate check 11 pins the
titled img ("Pic" in the unit tests).

### §4.7 `fetchRelatives` semantics + partial-tree ordering
The live text does not pin what "relatives" means beyond the
name. Implemented: `false` = node + full subtree; `true`/default
= + ancestor chain + siblings of the node and of each ancestor,
siblings WITHOUT their subtrees (the incremental-fetch use).
Also: a partial reply is serialized in DOCUMENT order, so with
relatives the RootWebArea sorts first — the gate asserts the
target by role/name, not by position, and the integration test
passes `fetchRelatives:false` so the target is nodes[0]. Both
choices are one-line changes if Chrome shows otherwise (§5.1).

## §5. Deviations, open notes, and behavior notes

### §5.1 Tier 1 design decisions (documented, not Chrome-verified)
- **No `::before`/`::after`/`::marker`** in name-from-content:
  Veyra has no generated content support.
- **`input`/`textarea` `value`** comes from the `value` attribute
  / text content. JS-mutated `.value` lives in the veyra-js
  `InputState`, unreachable from a pure DOM+style build without
  evaluating JS (same class of limitation as `checked`, which
  reads the attribute). A `focused` element's live value is the
  same story.
- **The `hidden` AXProperty is NOT emitted**: hiddenness is
  carried by `ignored` + `ignoredReasons` (`notVisible`,
  `ariaHiddenElement`, `ariaHiddenSubtree`) instead of duplicating
  it as a property.
- **`<html>` is not an AX node** (it IS the document); the
  `RootWebArea` node's children are the AX children of the
  document element. `<body>` is a plain `generic` node. (The
  HTML-AAM changelog says `html` → `document`, `body` →
  `generic`; the builder's choice matches Chrome's observable
  top-level shape — RootWebArea directly containing content —
  but was not verified against Chrome here.)
- **Root node role** is `"RootWebArea"` (Chrome's string) with the
  document title as its name — the plan never specified the root
  node; this is the builder's choice, gated.
- **`img` role string is `"img"`**, not ARIA 1.3's preferred
  synonym `"image"` — `"img"` is what Chrome's CDP reports.
- **`queryAXTree` matching is exact and case-sensitive** for both
  role and name (the protocol text does not pin it; exact match is
  the Blink reading). **Tristate values are the strings
  `"true"`/`"false"`/`"mixed"`** (Chrome's wire encoding for
  `AXValueType: "tristate"`).
- **Boolean properties are included only when true**, EXCEPT
  `checked` (always for checkbox/radio/menuitemcheckbox/
  menuitemradio/switch) and `selected` (always for option) —
  their false value is informative. `value` is always present
  for textbox/searchbox/combobox/listbox (even ""), and always
  for slider/spinbutton (number, HTML midpoint default 50 for
  `<input type=range>` with no value).
- **`fetchRelatives` / partial ordering**: see §4.7.
- **`pressed`** (`aria-pressed`, tristate) was ADDED to the Tier 1
  property set (the plan's §3.4 list omits it): the toggle-button
  analogue of `checked`, same `aria-*` shape, 3 lines + 1 unit
  test. `hasPopup`, `orientation`, `roledescription`, `url` were
  NOT added (not in the plan's list).
- **Uninteresting prune**: a nameless `generic` with NO AX children
  at all (and not focusable) is dropped; a generic WITH children
  is kept as a structural wrapper (Chrome keeps generic divs with
  content — verified by inspection of Chrome's tree shape, not by
  a live Chrome run here).
- **StaticText nodes ARE included** for non-whitespace-only text
  runs (Chrome does this; the plan never mentioned them). Pure
  whitespace runs are skipped.

### §5.2 Pre-existing DOM gaps found while gating (NOT M153 bugs, NOT fixed here)
- **`<th>` crashes Playwright's in-page ariaSnapshot distiller.**
  Bisected 2026-11-30: 12 minimal pages, only the two containing
  `<th>` fail (`TypeError: cannot convert 'null' or 'undefined'
  to object` at `TH` → `getImplicitAriaRole`). The distiller's TH
  role logic reads table-structure IDL (`table.rows` /
  `row.cells` / `cellIndex` class of APIs) that Veyra does not
  implement. A table with only `<td>`/`<caption>` snapshots fine.
  Consequence: the gate's oracle check runs on a th-free page
  (`/oracle`); the CDP tree itself handles tables fine (check 22).
  Follow-up: implement the table-structure IDL (or find the exact
  property the distiller reads) — a DOM milestone, not an AX one.
- **`input.labels` / `label.control` / `label.htmlFor` are
  unimplemented** (all read `undefined` in-page). Playwright's
  distiller resolves labels through them, so `page.ariaSnapshot()`
  shows a for/id- or wrapping-labelled textbox as unnamed
  (`- text: Name` + `- textbox`). The CDP tree resolves labels by
  DOM traversal and is unaffected (gate checks 5 and 10 prove it).
  Follow-up: implement the label IDL — a DOM milestone.
- Both gaps are named follow-ups for a future milestone, not
  M153 scope.

### §5.3 Out of scope (plan §5, unchanged)
Events, full AccName (ruby, table caption/figcaption as name — the
caption/figcaption-as-name cases ARE implemented for table/figure;
ruby, details/summary, meter/progress as name sources are not),
`chromeRole`, `AXValue.sources`, shadow DOM/iframes, DOMSnapshot,
`hiddenRoot`, BiDi `accessibility` locator (§2.5).

## §6. Verification tallies (builder's own runs)

- Gate ax-tree: **44/44** (log `~/workspace/m153-logs/gate-ax.log`).
- Negctl vs preserved M152 binary (`e7bce297…`, sha verified
  before the swap; M153 binary restored after with `cmp` +
  sha256 `e6cfd61a…`): **2/44** — check 13 passes vacuously
  (absence is trivially true with no tree at all) and check 37
  (ariaSnapshot oracle) passes by design; the other 42 fail
  (log `~/workspace/m153-logs/gate-ax-negctl.log`).
- New tests: 30 engine-api unit tests (`ax::tests`, all pass —
  `veyra-engine-api --lib` is 39/39: 9 pre-existing + 30 ax) + 1
  devtools integration test (`ax_get_partial_tree_all_three_ids`,
  passes). `veyra-js --lib`: **242/242** (unchanged from M152 —
  no new tests there, only the 9-line accessor + the stub twin).
- Battery: **1761 / 1781 / 1761-effective / 66** (default /
  realtext / nodefault / stub), TND **103 / 47** (failed set
  IDENTICAL to M152's — the +30 passed are the ax tests), fuzz
  **2000/2000, 0 panics, slowest 940 µs** (#1710), M11 style ✓ +
  geometry ✓, cross-check **5472** (M152: 5349; delta +123 =
  31+31+31+0+30, exactly the new tests). Nodefault as-run was
  1760/1 — the one failure is the known
  `m12_probe_layouts_stay_out_of_phases` flake, isolated re-run
  1/1 pass (effective 1761/0).
- Regressions: **180/180** (179 → 180 — `playwright-ax-tree.mjs`
  joined via the globs; its own reg log shows 44/44).
- Raw: **16/16**. Gate 3: **23/23**.
- Probes: modern **11/11 BiDi, 11/11 CDP** (firstFailure null on
  all 11 sites both drivers), old **3/3**. Wikipedia goto as-run:
  CDP modern 9,541 ms, old probe 9,351 ms (no flake proof needed
  this time).
- jscompat: **80/0/0 BiDi, 80/0/0 CDP**, cross-path **6/6**.

## §7. Parent verification and verdict

Parent, 2026-11-30 ~16:05–17:28 WIB. Own builds, own gates, own
negctl, own battery, own regressions/raw/gate3/probes/jscompat,
own CDP recount, own source reads. Verdict: **PASS**.

### §7.1 Own build — the builder's shas did NOT reproduce (first time since M149)

Parent forced rebuild (touched all six edited `.rs` files,
`cargo build --offline` debug + release, both exit 0):
- parent debug `4262c2ddc3e98943…`, release `4945a928b9b750b8…`
- builder claimed debug `e6cfd61aa6199466…`, release
  `df22eb6409170257…` (preserved in `~/workspace/m153-logs/`,
  shas re-verified in place by the parent — the copies are what
  the builder said they are).

The parent investigated rather than hand-waving it. Timeline
from the builder's log dir: builder builds 14:29–14:32 (logs 0
bytes — cargo no-ops, the binary was already built at 14:27),
preserves the binary 14:35, gates 14:41, battery from 14:42
(the stub-twin fix lands during the battery, after the
preserve). The stub twin is `#[cfg(not(feature = "js"))]` — it
cannot change the default binaries, so it does not explain the
mismatch. What does explain it: after the parent's own battery
(`cargo test`), `target/debug/veyra` became a THIRD sha,
`d8f1fda404a3d2c4…`. Three builds of the same tree, three
different shas — incremental compilation is not deterministic
on this VM right now (the builder's 14:27 build, the parent's
16:07 forced rebuild, and the cargo-test rebuild all differ).
No source difference is behind it: the parent ran the full
44-check gate on BOTH binaries — the builder's
(`e6cfd61a…`, log `gate-ax-builderbin.log`) and the parent's
(`4262c2dd…`, log `gate-ax.log`) — **44/44 on both, zero
differences**. The parent's binary (forced rebuild from the
current tree) is preserved in `~/workspace/m153-logs-v/`
(`veyra-m153-debug` + `veyra-m153-release`) and is the
canonical M153 binary for the next milestone's negctl; the
builder's copies stay untouched in `~/workspace/m153-logs/` as
its record. The wrap-up cites the parent's shas.

### §7.2 Own gate + negctl

Gate `playwright-ax-tree.mjs` on the parent binary: **44/44,
0 FAIL** (`{"ok":true,"passed":44,"failed":[],"total":44}`).
Negctl vs the preserved M152 binary (`e7bce297…`, sha verified
before the swap; parent binary restored after with `cmp` +
sha `4262c2dd…`): **2/44** — passing exactly check 13
(display:none omission, vacuous with no tree at all) and check
37 (ariaSnapshot oracle, passes by design); the other 42 fail.
Matches the builder's 2/44 exactly, including which two pass.

### §7.3 The seven plan corrections — parent-verified against the protocol text

§4.1–§4.4 were verified by the parent directly from the
bundled `browser_protocol.json`
(`crates/veyra-bidi/tests/client/node_modules/devtools-protocol/json/browser_protocol.json`,
the version Playwright 1.65.0 ships):
- §4.1: no `queryAXObject` anywhere; `QueryAXTreeRequest`
  at d.ts:3096. Correct.
- §4.2: `getRootAXNode` (d.ts:3052) and
  `getAXNodeAndAncestors` (d.ts:3064) exist. Correct — 8 arms.
- §4.3: `fetchRelatives` doc: "Whether to fetch this node's
  ancestors, siblings and children. Defaults to true."
  (d.ts:3023). Correct.
- §4.4: `getRootAXNode`, `getAXNodeAndAncestors`,
  `getChildAXNodes` each carry "Requires `enable()` to have
  been called previously."; the other three do not. Correct.
§4.5–§4.6 (WAI-ARIA name-from-content list; `img` without
`alt`) were verified behaviorally through the gate (check 21
pins listitem names `""`; check 11 pins the titled `img`),
not by a fresh read of the ARIA texts — the builder's
citations (WAI-ARIA 1.2 §5.2.8.5 Rec 2023-06-06; HTML-AAM)
are on the record in eval §2. §4.7 (fetchRelatives semantics
+ partial ordering) is the builder's documented choice where
the live text is silent; the gate asserts it. All seven are
owned by the parent in the plan's place — the M153 plan's
§2 was wrong in four places and incomplete in two, and the
builder, not the parent, found all of them by reading the
live text first. The plan is corrected on this record.

Source reads by the parent: 8 `Accessibility.*` dispatch
arms in `server.rs` (:3449–3564), `mod ax` (`lib.rs:7`),
`active_element_node` in BOTH impls (`runtime.rs:3804` js,
`:4773` non-js stub twin), `Session.ax_enabled` + 
`require_ax_enabled` (`server.rs:1139`, `:1187`, `:1770`).

### §7.4 One builder typo corrected: TND is 103/47, not 103/52

The eval §§0 and 6 (and the builder's handoff) write TND
`103/52`. The builder's own `battery-true-nodefault.log`
tallies **103 passed, 47 failed**, and the parent extracted
both failed sets from the logs and diffed them: the M153 set
is IDENTICAL to M152's (47 names, zero diff either way). The
correct number is **103/47** — +30 passed (the ax tests), +0
failed. The cross-check 5472 (1761+1781+1761+66+103) uses
only the passed count and stands.

### §7.5 Own battery (parent driver, restarted once)

A VM restart killed the parent's first battery run mid-compile
of the default phase (0 results, `battery-progress.txt`
showed only `START default 16:13:02`); the parent restarted
it from zero at 16:15:39 (M152 precedent). Final tallies,
all from the parent's own logs in `~/workspace/m153-logs-v/`:
default **1761/0**, realtext **1781/0**, nodefault **1761/0**
(clean as-run — the builder's `m12_probe_layouts_stay_out_of_phases`
flake did not even appear), stub **66/0**, TND **103/47**
(failed set identical to M152, see §7.4), fuzz **2000/2000,
0 panics, slowest 791 µs**, M11 style ✓ + geometry ✓,
cross-check **5472**. `veyra-engine-api --lib` **39/39**,
`veyra-js --lib` **242/242**. Delta vs M152:
+31/+31/+31/+0 (+30 ax tests + 1 devtools integration test;
the integration test is not in the battery phases).

### §7.6 Own suites

- Regressions **180/180 effective** (179/180 as-run — only
  `playwright-wikipedia.mjs`, the known DEBUG 10 s timeout
  flake; parent proof on the release binary with a 30 s
  timeout: goto **13,664 ms**, bodyChars **146,859**, title
  "Internet - Wikipedia", log `wiki-proof.log`). The new
  `playwright-ax-tree.mjs` reg log shows 44/44.
- Raw **16/16**. Gate 3 **23/23**.
- Probes modern **11/11 BiDi, 11/11 CDP** (all 11 sites
  `firstFailure: null` on both drivers). Old probe 2/3 as-run
  (Wikipedia 10 s goto timeout — modern-probe goto times on
  this binary were 15,054 ms BiDi / 14,935 ms CDP, which is
  why the 10 s probes flake) → **3/3 effective** on the same
  release-binary proof as the regressions.
- jscompat **80/0/0 BiDi, 80/0/0 CDP**, cross-path **6/6**.
- CDP recount from dispatch code (parent): 108 distinct
  `Domain.Method` strings, 16 of them event names, **92
  methods / 16 domains** — the 8 Accessibility arms verified
  individually by grep. (Re-run 4 subtracted 14 events from
  98 strings; the parent counts 16 event strings now — a
  counting-detail difference in the event list, not a method
  difference: 84 pre-AX + 8 AX = 92 either way.)

### §7.7 Notes carried forward

- The two pre-existing DOM gaps the builder bisected while
  gating (§5.2) are real and stay open: `<th>` crashes
  Playwright's in-page ariaSnapshot distiller (missing
  table-structure IDL), and `input.labels` / `label.control` /
  `label.htmlFor` are unimplemented (the distiller shows
  labelled textboxes as unnamed; the CDP tree is unaffected —
  gate checks 5 and 10 prove it). Both are DOM-milestone
  follow-ups, not M153 scope.
- `focused` reads the real `document.activeElement` (the
  plan §5 always-false fallback was not needed); the non-js
  stub twin makes it always false without JS, as the plan
  allowed.
- AX events (`loadComplete` / `nodesUpdated`) are still not
  emitted; the BiDi `accessibility` locator stays rejected
  (the builder read the BiDi text — exact matching semantics
  are unpinned, per plan §4b). First follow-ups.
- The sha non-reproduction (§7.1) is new: the parent's
  forced rebuild has reproduced the builder's shas exactly
  in M149–M152 and now does not. Behaviour is identical
  (44/44 on both), so this is recorded as a build-artifact
  observation, not a code finding — but the next milestone's
  negctl must use the parent-preserved binary, and if the
  pattern repeats, the cause (incremental state) should be
  investigated rather than assumed.

### §7.8 Verdict

**M153 PASS.** The engine now computes a real accessibility
tree (AccName 1.2 + HTML-AAM roles, name, properties,
pruning — all gated), and the CDP Accessibility domain
exposes it through 8 methods (CDP 83 → 91, domains 15 → 16).
Every suite matches or beats the M152 baseline; the negctl
discriminates exactly as designed; the seven plan corrections
are verified against the live protocol text. The M152→M153
chain is DONE; the choice opens again.

### §7.9 Correction (2026-11-30, re-run 5 fase 2): the CDP method count is 91, not 92

The "84 → 92" figure in §§0/4.2/7.8 of this eval (and in ED §160, ROADMAP, COMPATIBILITY, MEMORY.md, and the M153 DONE report to El) is wrong. It came from the run-2 counting convention: distinct `Domain.Method` strings in the devtools dispatch region minus 14 supposed event names. Re-run 5 fase 2 re-counted from the dispatch code (`server.rs:2241-6292`): the region holds **106** distinct strings. Its first correction — that three of the 14 names do not exist in code (`Page.frameStartedLoading`, `Page.frameStoppedLoading` zero occurrences; `Target.targetCrashed` only a comment) and `DOM.setChildNodes` IS an event — was right, but its replacement count of 12 events was still short: the parent's own source check (a Python extraction of every `CdpEvent::new`/`for_session` string argument in the region) found **15** emitted events, adding `Page.lifecycleEvent` (~5615-5660), `Page.navigatedWithinDocument` (~5788-5820), and `Target.detachedFromTarget` (~5482, 5493) to the list. (An earlier draft of this note misnamed the third as `Target.targetInfoChanged`; that name was already subtracted in the fase-2 count — the testing side caught the label error the same day, totals unaffected.) **106 − 15 = 91 methods across 16 domains.** The true absolutes are run 3: 82, run 4: 83 — the claimed 82/84 were off by 0/+1 respectively — and the M153 delta is still exactly +8 (the eight Accessibility arms). The §0/§4.2/§7.8 figures in this eval have been corrected in place to 83 → 91; the testing side was asked to correct its §13.7 (94 → 91) the same day.
