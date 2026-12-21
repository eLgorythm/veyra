# M153 — Accessibility tree (CDP Accessibility domain) — PLAN

## §0. Summary

El: "Lanjut accessibility tree" (2026-11-30 10:16 WIB, after M152). This is
a NEW surface, not a follow-up: Veyra has no accessibility tree at all
today — zero `aria-*` handling in the engine, no `Accessibility` domain
in CDP, and the BiDi `accessibility` locator is explicitly rejected
(`bidi_nodes.rs:522`: "Veyra has no accessibility tree").

Two probe facts from the parent audit (2026-11-30, M152 binary
`e7bce297…`, run by the parent, not the builder):

1. `page.ariaSnapshot()` **already works** on Veyra — the probe fixture
   returned a correct snapshot (`- heading "Title" [level=1]`,
   `- button "Save it": Save`, `- textbox "Name"`, `- link "Link":`,
   `- navigation: Nav`, `- button "Off" [disabled]`). Playwright
   1.65.0 computes it in-page via its injected script
   (`ariaSnapshot.ts` + `ariaSnapshotDistiller.ts`); `getFullAXTree`
   occurs **0 times** in `coreBundle.js` — Playwright never calls the
   CDP Accessibility domain for this. So ariaSnapshot needs NO engine
   work, and it becomes the gate's independent oracle: the engine tree
   must agree with it on the same fixture.
2. `Accessibility.getFullAXTree` throws today:
   `cdpSession.send: Protocol error (Accessibility.getFullAXTree):
   Method not found`. That is the actual M153 surface.

M153 builds the engine-side accessibility tree and exposes it through
the CDP Accessibility domain: 6 new dispatch arms (`enable`,
`disable`, `getPartialAXTree`, `getFullAXTree`, `getChildAXNodes`,
`queryAXObject`). Expected deltas: CDP **84 → 90 methods**,
**15 → 16 domains**; regressions **179 → 180** (one new gate script,
CDP-only); battery delta = the new engine unit tests (counted by the
builder, verified by the parent).

## §1. Scope

### In scope

1. **Engine AX tree computation** — new module
   `crates/veyra-engine-api/src/ax.rs` (next to `dom.rs`, which owns
   the `dom_*` query pattern this reuses). Pure DOM + computed style;
   NO layout/geometry dependency (AX nodes carry no bounds in the
   protocol — clients use `DOM.getBoxModel` for that).
   - Role resolution: explicit `role` attribute (first token;
     validated against the known-role list — an unknown token falls
     back to the implicit role, per ARIA) + the implicit-role table
     in §3.
   - Accessible name, Tier 1 sources in order (§3): `aria-labelledby`
     → `aria-label` → `<label for>` / wrapping `<label>` → name from
     content → `title` → `placeholder` / `alt` / control `value`.
   - Properties, Tier 1 set (§3): `disabled`, `checked`, `expanded`,
     `selected`, `level`, `required`, `readonly`, `invalid`,
     `multiline`, `hidden`, `focusable`, `focused`, `live`,
     `atomic`, `relevant`, `value` (text-like controls).
   - Pruning (§3): `display:none`, `visibility:hidden`, `hidden`
     attribute, `aria-hidden="true"` subtrees, presentational roles
     (`presentation`/`none` — node ignored, children promoted), and
     the `uninteresting` prune (generic + no name + no non-ignored
     descendants → omitted).
   - Node ids: `AXNodeId` is a string from a per-build counter in
     document order; `backendDOMNodeId` is the DOM backend id (the
     SAME counter the DOM domain uses — `nodeId == backendNodeId`,
     server.rs:3173 — so AX nodes cross-link with `DOM.getDocument`
     nodes). Every method call rebuilds the full tree from the live
     document and answers from it (stateless; deterministic ids make
     repeated calls return the same ids for the same document).
2. **CDP Accessibility domain** in `crates/veyra-devtools`
   (`server.rs` dispatch + `actor.rs` engine calls, following the DOM
   domain pattern: `Self::dom_ids` for id parsing, `require_target`,
   the `dom_enabled`-style session flag).
   - `Accessibility.enable` / `disable` — session flag `ax_enabled`,
     same shape as `DOM.enable`. The four query methods work WITHOUT
     a prior `enable` (one-shot queries, Chrome-compatible — the
     builder verifies this against the live protocol doc before
     coding and corrects this plan on the record if it is wrong).
   - `getPartialAXTree` `{nodeId?, backendNodeId?, objectId?,
     fetchRelatives?}` → `{nodes}` — the subtree rooted at the node
     (default depth unlimited). `fetchRelatives: true` additionally
     includes the ancestor chain + siblings of the node.
   - `getFullAXTree` `{depth?, frameId?}` → `{nodes}` — the whole
     tree; `depth` absent = unlimited, `0` = root only.
     `frameId` accepted-ignored (Veyra has no iframes; any frameId
     refers to the only frame — documented).
   - `getChildAXNodes` `{id, frameId?}` → `{nodes}` — the direct
     children of the AX node with that id (resolved in the freshly
     rebuilt tree; unknown id → error).
   - `queryAXObject` `{nodeId?, backendNodeId?, objectId?,
     accessibleName?, role?}` → `{nodes}` — by id returns that one
     node; by `role`/`accessibleName` searches the tree. Matching
     semantics come from the live protocol doc (builder reads it,
     records it in the eval): plan default if the doc is silent is
     role = exact match, accessibleName = case-insensitive substring
     match, all matches returned.
   - Unknown node/backend/object id → error `-32602`, message style
     mirroring what `dom_describe_node` returns for a bad id (the
     builder checks and records the exact message).
   - **No events in Tier 1.** `loadComplete` / `nodesUpdated` are
     NOT emitted (nodesUpdated needs change tracking). `enable` /
     `disable` are pure state flags.
3. **Gates + tests** (§4).

### Out of scope (named, not built)

- The BiDi `accessibility` locator unblock — FIRST follow-up after
  M153 (it consumes the same tree, but its matching semantics come
  from the BiDi spec text, which nobody has read in this session;
  see §4 stretch item).
- Full AccName 1.2: ruby annotation, table caption / figcaption as
  name sources, `aria-describedby` as a name source (it is a
  DESCRIPTION source — Tier 1 puts it in `description`, not `name`),
  `details`/`summary`, `meter`/`progress` value semantics.
- `chromeRole` (Chrome-only field — omitted, documented).
- `AXValue.sources` arrays (Tier 1 returns `name`/`value` WITHOUT
  sources; Chrome includes them — documented deviation).
- Shadow DOM, iframes (none exist), `DOMSnapshot`, live-region
  eventing, `hiddenRoot`.
- `page.ariaSnapshot()` — already works; it is a gate oracle, not a
  deliverable.

## §2. Spec foundation (live text, read 2026-11-30)

Method/param/return shapes are pinned from the **bundled
`devtools-protocol` types** shipped with Playwright 1.65.0
(`crates/veyra-bidi/tests/client/node_modules/devtools-protocol/types/protocol.d.ts`,
`Accessibility` namespace lines 2827–3149 — the same protocol version
the gates run against). The builder MUST cross-check these against
live `browser_protocol.json` before coding and correct this plan on
the record if they differ:

- `AXNode`: `nodeId: AXNodeId` (string), `ignored?: boolean`,
  `ignoredReasons?: AXProperty[]`, `role?: AXValue`,
  `chromeRole?: AXValue`, `name?: AXValue`, `description?: AXValue`,
  `value?: AXValue`, `properties?: AXProperty[]`,
  `parentId?: AXNodeId`, `childIds?: AXNodeId[]`,
  `backendDOMNodeId?: DOM.BackendNodeId`, `frameId?: Page.FrameId`.
- `AXValue`: `type: AXValueType` (`boolean` | `tristate` |
  `booleanOrUndefined` | `idref` | `idrefList` | `integer` | `node` |
  `nodeList` | `number` | `string` | `computedString` | `token` |
  `tokenList` | `domRelation` | `role` | `internalRole` |
  `valueUndefined`), `value?: any`, `sources?: AXValueSource[]`.
- `AXPropertyName` (the full enum is at protocol.d.ts:122 — the Tier 1
  subset is §3; the rest is NOT built).
- `GetPartialAXTreeRequest`: `nodeId?: DOM.NodeId`,
  `backendNodeId?: DOM.BackendNodeId`,
  `objectId?: Runtime.RemoteObjectId`, `fetchRelatives?: boolean`.
  Response: `{nodes: AXNode[]}`.
- `GetFullAXTreeRequest`: `depth?: integer`, `frameId?: Page.FrameId`.
  Response: `{nodes: AXNode[]}`.
- `GetChildAXNodesRequest`: `id: AXNodeId`, `frameId?: Page.FrameId`.
  Response: `{nodes: AXNode[]}`.
- `QueryAXObjectRequest`: `nodeId?: DOM.NodeId`,
  `backendNodeId?: DOM.BackendNodeId`,
  `objectId?: Runtime.RemoteObjectId`, `accessibleName?: string`,
  `role?: string`. Response: `{nodes: AXNode[]}`.
- Events (NOT built, §1): `loadComplete`, `nodesUpdated`.

Role + name rules come from **ARIA in HTML** (implicit roles) and
**AccName 1.2** (name computation). The parent did NOT read those two
live texts in this session — the builder MUST read them before coding
and record the exact steps it implemented (with section numbers) in
the eval §§3–4. The Tier 1 decisions below are the plan's, not
quotes: if live text contradicts a decision, the live text wins and
the correction goes on the record.

Lightpanda context (secondary, from the 2026-11-29 research note):
Lightpanda implements 22 CDP domains including `Accessibility` — this
milestone closes a known trail area. No method-level detail exists in
the notes; do NOT claim Lightpanda parity beyond "domain exists".

## §3. Design

### §3.1 Where the tree lives

New module `crates/veyra-engine-api/src/ax.rs`, exposed through the
EngineActor the same way `dom.rs` exposes `dom_describe_node`:
`pub fn ax_tree(&mut self, root: Option<NodeRef>, depth: Option<i32>, fetch_relatives: bool) -> Result<Vec<AxNodeJson>, String>`
(or the closest shape the code wants — the eval records the final
signature). The CDP server calls it through a new `actor.rs` method
(`ax_tree(target_id, ...)`) following `dom_describe_node` at
actor.rs:1535. Inputs the module reuses (all verified present by the
parent audit):

- DOM traversal + attributes: `NodeRef` children / `getAttribute`
  (the same `NodeRef` the `dom_*` methods resolve via
  `dom_resolve_target`).
- Ids: `tab_js().dom_registry.id_for(&node)` — the one-counter scheme
  (`nodeId == backendNodeId`).
- Computed style: `computed_style_for(&node)` (lib.rs:4736) returns
  `Option<ComputedStyle>` whose `values: FxHashMap<PropertyId,
  Rc<CssValue>>` carries `display` / `visibility` — read them through
  the `PropertyId` map, the same way the style engine does. A node
  with no computed style (not yet styled) is treated as rendered
  (never pruned on style grounds alone).
- Focus state: `focused` reads the engine's focus state — reuse
  whatever `document.activeElement` reads (M126 click-to-focus);
  the eval records the exact source.

### §3.2 Implicit-role table (Tier 1)

Explicit `role` wins when it names a known role (first token only;
unknown token → implicit role). Implicit mapping — implement every
row; the gate asserts each one:

| Element | Role |
|---|---|
| `a[href]`, `area[href]` | `link` |
| `a` without href, `div`, `span`, `p` | `generic` |
| `article` | `article` |
| `aside` | `complementary` |
| `button` | `button` |
| `h1`–`h6` | `heading` (`level` property = 1–6) |
| `header` / `footer` | `banner` / `contentinfo` — ONLY when not a descendant of `article`, `aside`, `main`, `nav`, `section` (context rule from ARIA in HTML); otherwise `generic` |
| `img[alt]` (non-empty) | `img` |
| `img[alt=""]`, `img` without alt in Tier 1 | `presentation` (node ignored; see §3.4) — Chrome treats a missing `alt` as `img` with an empty name in newer versions; Tier 1 follows the ARIA-in-HTML rule (missing alt → `img` is WRONG for Tier 1 — the builder checks the live text and records which behavior it implemented; the gate pins the implemented one) |
| `input[type=button|submit|reset]` | `button` |
| `input[type=checkbox]` | `checkbox` |
| `input[type=radio]` | `radio` |
| `input[type=range]` | `slider` |
| `input[type=number]` | `spinbutton` |
| `input[type=text|search|tel|url|email|password]` or no type | `textbox` |
| `input[type=hidden]` | pruned (not rendered) |
| `li` | `listitem` |
| `main` | `main` |
| `nav` | `navigation` |
| `ol`, `ul` | `list` |
| `select` (no `multiple`, no `size>1`) | `combobox` |
| `select[multiple]`, `select[size>1]` | `listbox` |
| `option` | `option` |
| `section` with an accessible name | `region`, else `generic` |
| `form` with an accessible name | `form`, else `generic` |
| `table` | `table` |
| `tr` | `row` |
| `td` | `cell` |
| `th[scope=col]` / `th[scope=row]` / `th` (default col) | `columnheader` / `rowheader` |
| `textarea` | `textbox` (`multiline` property true) |
| `fieldset` | `group` |
| `hr` | `separator` |
| `video`, `audio` | `generic` (Tier 1 approximation, documented) |
| `head`, `title`, `script`, `style`, `meta`, `link` | pruned (not rendered) |

`role` attribute values that are NOT in the known-role list (the
`AXValueType: role` vocabulary — the builder takes the list from the
live ARIA spec, not from memory) fall back to implicit. `role="none"`
/ `role="presentation"` are the presentational case (§3.4), not the
unknown-role case.

### §3.3 Accessible name (Tier 1 order)

For every non-ignored node, in this order, first non-empty wins:

1. `aria-labelledby` — ids in document order; the referenced elements'
   text (their name-from-content, hidden text excluded); id cycles
   broken by a visited-set; a missing id is skipped, not an error.
2. `aria-label` — verbatim (whitespace-normalised).
3. Form controls: `<label for=id>` / wrapping `<label>` text.
4. Name from content (only for roles that take it: `link`, `button`,
   `heading`, `cell`, `listitem`, `option`, `rowheader`,
   `columnheader`, `term`… — the builder takes the exact list from
   AccName 1.2 step 2F and records it): recursive text content of
   the node, hidden text excluded, `alt` text of descendant images
   included.
5. `title` attribute.
6. Element-specific fallbacks: `placeholder` (textbox),
   `alt` (`img`), `value` for `input[type=button|submit|reset]`
   (their `value` attribute), `select` → selected `option` text.

`aria-describedby` goes to `description` (same id-resolution as
step 1), never to `name`. Whitespace normalisation: collapse runs of
whitespace to one space, trim — the same rule Playwright's in-page
computation uses (the gate cross-check in §4 depends on it).

### §3.4 Properties + pruning

Properties (Tier 1, `AXProperty` name → `AXValue`):

- `disabled`: `true` iff the element is disabled — `disabled`
  attribute on button/input/select/textarea, `aria-disabled="true"`,
  or a descendant of a disabled `fieldset` (first `legend` child
  exempt — implement the exemption, it is cheap).
- `checked`: `checkbox`/`radio` — `checked` attribute / `aria-checked`
  (`"mixed"` → tristate value).
- `expanded`: `aria-expanded` present (`"true"`/`"false"`).
- `selected`: `option` selected / `aria-selected`.
- `level`: heading level / `aria-level`.
- `required`: `required` attribute / `aria-required="true"`.
- `readonly`: `readonly` attribute / `aria-readonly="true"`.
- `invalid`: `aria-invalid` (`"true"` → true; `"false"`/absent →
  property omitted, not false — Chrome omits false-valued
  properties; Tier 1 follows: OMIT a property when its value is
  the default/false, except `disabled`/`checked`/`selected` where
  Chrome reports the value explicitly — the builder checks the live
  behaviour against Chrome's shape in the protocol doc and records
  the rule it implemented).
- `multiline`: `textarea` → true.
- `hidden`: node is `aria-hidden` or CSS-hidden — only present when
  true (it is an `ignoredReasons` entry otherwise, see below).
- `focusable`: natively focusable element (`a[href]`, `button`,
  text-like `input`, `select`, `textarea`, `[tabindex]`) and not
  disabled; `tabindex="-1"` → focusable true (programmatically
  focusable) — the builder records the exact rule.
- `focused`: true iff the node is `document.activeElement`.
- `live` / `atomic` / `relevant`: from `aria-live` /
  `aria-atomic` / `aria-relevant` attributes when present.
- `value`: current value for text-like `input` / `textarea` /
  `select` (selected option text) / `slider` / `spinbutton`
  (numeric value); absent otherwise.

Pruning (a pruned node is either omitted from `nodes` or present with
`ignored: true` + `ignoredReasons` — Tier 1 rule: nodes pruned for
being non-rendered (`display:none`, `hidden` attribute, `head` etc.)
are OMITTED; nodes pruned for `aria-hidden` / `visibility:hidden` /
presentational role are PRESENT with `ignored: true` and the reason
— this matches Chrome's `ignoredReasons` shape and lets the gate
assert the reason):

- `display:none` (computed style) → omitted.
- `hidden` attribute (and `input[type=hidden]`) → omitted.
- Non-rendered elements (`head`, `title`, `script`, `style`, `meta`,
  `link`) → omitted.
- `visibility:hidden` / `visibility:collapse` (computed style) →
  `ignored: true`, reason `notVisible`.
- `aria-hidden="true"` → the node `ignored: true`, reason
  `ariaHiddenElement`; its descendants `ignored: true`, reason
  `ariaHiddenSubtree`.
- `role="presentation"` / `role="none"` → `ignored: true`, reason
  `presentationalRole`; its children are PROMOTED (they attach to
  the node's parent in the AX tree).
- `img[alt=""]` → `ignored: true`, reason `emptyAlt` (when the
  implemented role rule makes it presentational; see §3.2).
- Generic + no name + no non-ignored descendants → omitted, reason
  `uninteresting` (the node never appears, so the reason is only
  visible in the eval's reasoning — the gate asserts the omission,
  not the reason string).

`childIds` / `parentId` follow the PROMOTED structure (a promoted
child's `parentId` is the presentational node's parent).

### §3.5 Server wiring

- `server.rs`: six new arms in the dispatch `match`, next to the DOM
  arms. `enable`/`disable` set `session.ax_enabled` (new session
  field, same shape as `dom_enabled`). The four query arms parse ids
  with the existing `Self::dom_ids` helper (it already enforces
  "exactly one of nodeId, backendNodeId or objectId" — reuse it
  verbatim for `getPartialAXTree` / `queryAXObject`; `getFullAXTree`
  takes no node; `getChildAXNodes` takes `id` as a plain string
  field, required, non-empty).
- `actor.rs`: one new method (e.g. `ax_tree(target_id, root_ids,
  depth, fetch_relatives) -> Result<Value, String>`) that calls the
  engine's `ax_tree` and returns the `nodes` JSON array. Error
  propagation: engine `Err` → CDP error `-32602` with the engine
  message (same as the DOM arms).
- No new event types. No changes to `bidi_nodes.rs` (the BiDi
  locator stays rejected — §4 stretch decides otherwise).
- The `nodes` array is FLAT (Chrome shape): every node carries
  `nodeId`, `parentId`, `childIds`; `getFullAXTree` returns the whole
  flat list, root first. `getPartialAXTree` returns the rooted
  subtree flat, root first. `getChildAXNodes` returns the children
  flat (each child carries its own `childIds` for further descent).

## §4. Gates (NEW scripts — there is nothing to extend)

One new script, CDP-only (BiDi has no accessibility module):

- `crates/veyra-devtools/tests/client/playwright-ax-tree.mjs`
  (picked up by the `playwright-*.mjs` glob in run-regressions.sh,
  so regressions go 179 → 180). Fixture page served from a local
  `http` server in the script (same shape as the cors-fetch gate —
  no `page.setContent`, which does not work on Veyra: it needs
  `document.write`). Fixture covers: every row of the §3.2 table;
  name sources (labelledby, label, wrapping label, text content,
  title, placeholder, alt); states (disabled incl. fieldset,
  checked/mixed, expanded, selected, heading levels); pruning
  (display:none, visibility:hidden, hidden attr, aria-hidden
  subtree, presentation with promoted children, uninteresting
  generics); `role="none"` on a `ul` (children promoted to the
  parent); unknown `role="nonsense"` (falls back to implicit).
  Checks (count them in the script; the eval records the count):
  1. `getFullAXTree` — every expected node present with the right
     role/name/properties; parent/child linkage consistent
     (every `childIds` entry exists; every non-root node has a
     `parentId` that lists it); `backendDOMNodeId` cross-checked
     against `DOM.getDocument` node ids for the same elements.
  2. `getFullAXTree` with `depth: 0` (root only) and `depth: 1`.
  3. `getPartialAXTree` by `nodeId` (from the full tree), by
     `backendNodeId`, and by `objectId` (via `DOM.resolveNode` on
     the DOM node id) — all three return the same subtree.
  4. `getPartialAXTree` with `fetchRelatives: true` (ancestors +
     siblings present) vs `false` (subtree only).
  5. `getChildAXNodes` on a container node (children match the
     full tree's `childIds`).
  6. `queryAXObject` by `role` (`button` → all buttons), by
     `accessibleName` (substring), by `nodeId`.
  7. `enable` then `disable` then a query still works; queries work
     WITHOUT a prior `enable` (one-shot, §3.5).
  8. Unknown node id → error (code + message recorded).
  9. **Cross-check**: `page.ariaSnapshot()` on the same fixture —
     its roles/names must AGREE with the AX tree node-for-node.
     Any disagreement is a FINDING, adjudicated in the eval (is the
     in-page computation or the engine tree wrong?) — never papered
     over by weakening the gate.
  10. Negctl (builder-run, reported in the eval): the same script
      against the preserved M152 binary — all four query methods
      fail `Method not found` (0/N passing; the script exits
      non-zero on the old tree).

Unit tests (engine): role-table rows, name-computation cases
(labelledby chain + cycle, label, title, placeholder), pruning
cases (display:none, aria-hidden subtree, presentational promotion,
uninteresting). Integration test in
`crates/veyra-devtools/tests/integration.rs` (following
`dom_describe_node_all_three_ids`): `getPartialAXTree` by all three
id forms returns the same subtree. The builder counts the new tests;
the parent verifies the battery delta.

### Stretch (§4b, only if the BiDi spec text is unambiguous)

Unblock the BiDi `accessibility` locator (`bidi_nodes.rs:522`):
read the BiDi spec's `locateNodes` accessibility section FIRST and
quote it in the eval; implement role (exact) + name matching ONLY if
the text pins the semantics. If the text is silent or ambiguous, the
locator stays rejected and this becomes the first follow-up. No
speculation, no invented matching rule.

## §5. Risks & non-goals (restated for the builder)

- The tree is DOM + computed style only; it does NOT know layout
  geometry, paint order, or visual overlap — two elements at the
  same position are both exposed (Chrome orders by paint; Veyra
  orders by document order — documented).
- `computed_style_for` returns `None` for an unstyled node — the
  plan treats that as rendered; if the style map is stale after a
  dynamic change, the tree is stale too (Tier 1 rebuilds per call
  but does not force a style recompute beyond what
  `computed_styles()` already does).
- `focused` depends on the engine's focus state; if the focus
  tracking turns out to be JS-side only, `focused` is reported
  `false` for every node in Tier 1 and the eval says so (no
  invented focus state).
- `img` without `alt` (§3.2) and the omit-vs-`false` property rule
  (§3.4) are the two places the plan is deliberately undecided —
  the builder reads the live text and pins them; the gate asserts
  the pinned behavior.
- Events, BiDi locator (unless §4b), full AccName, `chromeRole`,
  `AXValue.sources`, shadow DOM/iframes, `DOMSnapshot` — all out.

## §6. Verification (parent, own runs — NOT the builder's tallies)

Standard chain: own `cargo build --offline` (debug + release, shas
must reproduce the builder's); own gate runs (CDP script, both the
gate and the negctl vs the preserved M152 binary
`e7bce297b6879b3097ee33a0e7547b5d602bd87c5030edd3f1403f02265e0934`);
battery (expect +N lib tests vs M152's 1730/1750/1730/66, TND 73/47
unchanged, fuzz 2000/2000, M11 ✓✓); regressions 180/180 (one new
script); raw 16/16; Gate 3 23/23; probes 11/11 + old 3/3; jscompat
80/0/0 + 6/6. CDP method recount from dispatch code after the build
(expect 84 → 90, domains 15 → 16). Then eval §7, wrap-up
(ENGINE_DECISIONS §160, ARCHITECTURE §3.156, ROADMAP, COMPATIBILITY
"Since M153" — Accessibility is a NEW row, not an edit of the Fetch
row), MEMORY.md, goal entry, report to El in Indonesian.
