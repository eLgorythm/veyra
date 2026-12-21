# M164 PLAN — BiDi `accessibility` locator for `browsingContext.locateNodes`

Chain item 8 of 25. El picked "Gas item 8 dulu" 2026-12-05 06:51 WIB
(M163 DONE report choice: item 8 vs document.write Tier 2).
Tier 2 stays a separate follow-up, not cancelled. M79 / Bab IV parked.

## §0. Scope

Implement the `accessibility` locator type for BiDi
`browsingContext.locateNodes` — the last `locateNodes` locator type
still rejected. One command, no new methods, no CDP change
(CDP 92/16 unchanged), no new BiDi module. BiDi only.

Current state (parent audit 2026-12-05 06:5x, repo read directly):

- Parse accepts it: `crates/veyra-bidi/src/dispatch.rs:3245`
  `BidiLocator::Accessibility { name: Option<String>, role: Option<String> }`.
- Engine rejects it: `crates/veyra-engine-api/src/bidi_nodes.rs:522-526`
  `BidiNodeError::UnsupportedOperation("accessibility locators are not
  supported (Veyra has no accessibility tree)")` — the message is STALE:
  the tree exists since M153 (CDP Accessibility domain, 8 methods) and
  has stable ids since M163 (`ax_id = backend_dom_node_id`).
- The doc comment above `bidi_locate_nodes` (`bidi_nodes.rs` ~480)
  also still says `accessibility` = `unsupported operation`.
- `crates/veyra-bidi/tests/client/raw-bidi-locate-nodes.mjs` step 5
  asserts accessibility → `unsupported operation` (MUST be updated).
- `puppeteer-locate-nodes-bidi.mjs` (Gate 1) never exercises it.
- `error_code` (`crates/veyra-bidi/src/protocol.rs:32-48`) has NO
  `INVALID_SELECTOR`; `BidiNodeError` (`bidi_nodes.rs:182-187`) has no
  `InvalidSelector` variant. Both must be added (see D3).

## §1. Live spec — pinned 2026-12-05 (w3c.github.io/webdriver-bidi, crawled 2026-12-04 23:52 UTC)

### §1.1 `locate nodes using accessibility attributes`

1. If the selector contains NEITHER `role` NOR `name`, return error
   **`invalid selector`**.
2. Otherwise collect nodes using accessibility attributes.

### §1.2 `collect nodes using accessibility attributes` (context nodes, selector, max count, returned nodes)

For each context node, in order:

1. `match` = true.
2. If the context node implements `Element`:
   - If selector contains `role`: `role` = the **computed role** of the
     node; if `selector["role"]` **is not** `role` → `match` = false.
   - If selector contains `name`: `name` = the **accessible name** of
     the node; if `selector["name"]` **is not** `name` → `match` = false.
3. Otherwise (non-Element) → `match` = false.
4. If `match`: if max count reached, break; append the node.
5. Child nodes = the **element** children of the context node; recurse.

Notes the builder MUST respect (all verified against the live text
above, plus the Firefox reference implementation
`browsingContext.sys.mjs` `#collectNodesUsingAccessibilityAttributes`,
which implements the same steps verbatim):

- **Exact string equality, case-sensitive**, for both role and name
  (Infra "is not" — no substring, no case folding). There is no
  `ignoreCase` / `matchType` for this locator type.
- **Only ELEMENT nodes can match.** Text nodes never match, and the
  recursion descends into element children only. The DOCUMENT as a
  context node never matches (not an Element) — its element children
  are still searched.
- **The start node itself is checked** when it is an Element
  (unlike the `css` arm, which uses descendants only). A `startNodes`
  entry carrying the queried role/name MUST be returned.
- **No visibility filter.** The spec has none: `display:none` elements
  still have a computed role and an accessible name and MUST match.
- **Document order, depth-first pre-order** (context node first, then
  children). `maxNodeCount` caps the result (the shared `capped`
  code already does this — same result as the spec's mid-traversal
  break, just more work; acceptable and consistent with the other arms).
- **Unknown role values are NOT an error**: the computed role simply
  never equals them → empty `nodes: []`.
- **Neither `role` nor `name` is `invalid selector`** — not an empty
  result, not match-all.

### §1.3 What "computed role" / "accessible name" mean here

Veyra's `crates/veyra-engine-api/src/ax.rs` already computes both per
node (M153): `AxBuilder::resolve_role` (explicit `role` attribute,
first recognized token wins, else the HTML-AAM implicit role —
`header` → `banner` with the scoping rule, `button` → `button`,
`h1`–`h6` → `heading`, etc.) and `AxBuilder::accessible_name`
(AccName 1.2: labelledby → aria-label → label → content → title →
placeholder/alt/value). The locator MUST reuse these two functions —
**single source of truth, no parallel implementation** (see D1).

### §1.4 Client reality (verified in the installed Puppeteer 25.19.0)

- `bidi/ElementHandle.js:191-192` sends `{type: 'accessibility', …}`
  via `frame.locateNodes` — Puppeteer's `aria/` selector over a BiDi
  connection DOES drive this command. A Puppeteer gate is therefore
  meaningful, not decorative.
- WebdriverIO uses the same command for its `aria/` selector and falls
  back to a Classic XPath heuristic when it finds nothing — so an
  empty result here is observable client behaviour, not just a wire
  detail.

## §2. Design (mandated)

### D1 — Reuse `ax.rs`, do NOT walk the built tree

The arm walks the DOM (start nodes, else the document root) and, per
element, calls the SAME `resolve_role` + `accessible_name` the M153
tree builder uses. Do NOT walk `build_ax_tree`'s output: the tree
PRUNES uninteresting nodes (`dropped`) and the locator must match ALL
elements — including ones the tree drops (e.g. a plain `<div>` for
`{role: "generic"}`) and ones the tree hides (e.g. `display:none`).
Pruning is a tree-serialization concern, not a matching concern.

Consequence: `ax.rs` needs a small public per-call helper (exact shape
is the builder's choice, e.g. a function that builds the `id_index`
once per call — `accessible_name` resolves `aria-labelledby` through
it — then exposes `role_and_name(ctx, node) -> (String, String)`).
The helper MUST be the only place the two computations are invoked
from outside the tree builder; the locator arm calls it, nothing else
re-implements role/name logic.

### D2 — Exact-match arm, spec order

New arm in `Engine::bidi_locate_nodes` (`bidi_nodes.rs`, replacing the
rejection at :522): for each root (start nodes resolved as today, else
the document root), depth-first pre-order; check the node itself when
it is an element, then recurse into element children only. Match =
(`role` absent OR `role == computed role`) AND (`name` absent OR
`name == accessible name`). `name: ""` matches nameless elements
(their accessible name IS `""`) — no special case. The existing
`seen` dedup, `max_node_count` capping, and `bidi_node_remote_value`
serialization run unchanged after the arm — the change is confined to
matching.

`layout_before_js()` already runs before the arms; keep it (the name
computation reads the style snapshot the same way the innerText walk
does).

### D3 — Error codes

- Neither `role` nor `name` → **new** `BidiNodeError::InvalidSelector`
  (engine, in `bidi_locate_nodes`), mapped in `dispatch.rs` (~3172)
  to wire **`invalid selector`** via new
  `error_code::INVALID_SELECTOR` + `BidiError::invalid_selector`
  (`protocol.rs`). Do NOT reuse `invalid argument` for this case —
  the spec names a distinct code and WPT distinguishes it.
- `name` / `role` present but NOT a string → **`invalid argument`**
  (tighten `parse_bidi_locator`, `dispatch.rs:3245`: today a
  non-string is silently dropped to `None`, which can turn a malformed
  selector into a valid one — a real leniency bug, fix it here since
  the arm is being touched anyway). `locator.value` not an object is
  already `invalid argument`.
- Unknown locator type stays `invalid argument`; unknown context stays
  `no such browsing context`. The `UnsupportedOperation` rejection and
  its stale message are DELETED (both the code and the doc comment).

### D4 — Gates (two drivers, both required)

- **Raw-WS** `crates/veyra-bidi/tests/client/raw-bidi-locate-nodes.mjs`:
  update step 5 IN PLACE (it currently asserts `unsupported
  operation`) to the positive checks in §3, and add the error-shape
  checks. The script stays one of the 17 named raw runs — no count
  change from this file.
- **Puppeteer** NEW `crates/veyra-bidi/tests/client/puppeteer-locate-nodes-accessibility-bidi.mjs`:
  `page.$('aria/…')` / `page.$$('aria/…')` over the BiDi connection
  (the installed 25.19.0 drives `locateNodes` for `aria/` — §1.4).
  This file joins the `puppeteer-*.mjs` regression glob, so
  **regressions 230 → 231**. The builder verifies the exact Puppeteer
  `aria/` selector syntax against the installed version before
  writing the gate (do not guess it — `page.$('aria/Submit[role="button"]')`
  is the expected shape, confirm it).
- Gate-totality (M157 lesson): EVERY `evaluate` in a gate must be
  total (try/catch). Gate log format as usual (`.err` PASS lines,
  summary JSON to `.log`).

### D5 — What does NOT change

- CDP `Accessibility.queryAXTree` / the M153 tree: untouched.
- `bidi_node_remote_value` serialization, `maxDomDepth`, `disown`,
  `script.callFunction` node args: untouched.
- No new BiDi command, no new event. BiDi arm count unchanged
  (the `locateNodes` command already exists).

## §3. Gate checks

Fixture (served by the gate itself, one page): header with
`aria-label="Site header"` (implicit role `banner`), two
`<div role="banner" aria-label="bar">` (WPT shape), a
`<button id="save" aria-label="Save it">Save</button>`, a
`<button>Save it</button>` (name from content), an
`<input type="checkbox" aria-label="Remember me">`, a plain
`<div id="plain">x</div>`, a `<div role="banner" style="display:none"
aria-label="hidden banner">`, a nested `<div id="other">` subtree
for startNodes scoping, and text nodes throughout.

Raw-WS checks (in `raw-bidi-locate-nodes.mjs`, step 5 + new step 12):

1. role-only `{role: "banner"}` → header + both banner divs + hidden
   banner div, document order (4 nodes).
2. name-only `{name: "Save it"}` → both buttons (aria-label AND
   name-from-content), document order.
3. role+name `{role: "button", name: "Save it"}` → exactly the two
   buttons (both have role `button`).
4. role+name mismatch `{role: "button", name: "Nope"}` → `nodes: []`.
5. name-only `{name: "bar"}` → the two WPT divs, document order.
6. case-sensitivity: `{name: "save it"}` → `[]`; `{role: "Button"}` → `[]`.
7. neither `{}` → error `invalid selector`.
8. non-string fields `{name: 5, role: "button"}` and
   `{role: 7}` → error `invalid argument`.
9. unknown role `{role: "banana"}` → `[]` (no error).
10. startNodes: start at `#other` → only matches inside it; a start
    node that itself carries the queried role/name IS returned.
11. `maxNodeCount: 1` on check 1 → exactly the header; `maxNodeCount: 10`
    → all 4; document order preserved under the cap.
12. non-element exclusion + no visibility filter: text nodes never
    match; the `display:none` banner div matches check 1; plain div
    matches `{role: "generic"}`.
13. sharedId round-trip: a node located by `{role: "checkbox", name:
    "Remember me"}` is usable as a `script.callFunction` argument
    (its `checked` property reads back).
14. Existing steps 6 (unknown context / unknown locator type) unchanged.

Puppeteer checks (new script):

15. `page.$('aria/Save it[role="button"]')` finds the labelled button;
    `page.$$('aria/bar')` finds both WPT divs;
    `page.$('aria/Nonexistent')` → `null`.
16. `page.$('aria/Site header[role="banner"]')` finds the header
    (implicit role through the client path).

Negctl (vs the M163 fix-2b binary, debug `65fc9d2c…`): the old binary
answers EVERY accessibility locateNodes with `unsupported operation`.
Expected **0/16** — every positive check fails, and every
error-shape check fails too (wrong error code). WARNING (M160/M161
precedent — the plan's expectation has been wrong before): if any
check passes on the old binary, the builder MUST say so in eval §4
with the reason (e.g. a check whose harness treats an error as an
empty result) — the parent adjudicates in §7, it is not waved
through. Count negctl by `.err` PASS lines, not the summary JSON.

## §4. Builder notes

- Unit tests (mandatory, in the engine + dispatch test modules):
  parse cases (accessibility name/role, non-string name → err, empty
  value object → parses, engine errors `invalid selector`); engine
  match cases (role-only, name-only, both, neither, case, unknown
  role, start-node self-match, `display:none` match, `generic`).
  Zero new unit tests is NOT acceptable for a new match arm
  (M163 precedent: 309/309 with zero new tests was recorded as a
  gap — do not repeat it).
- The `AxBuilder` has no `new` — its fields are built inline in
  `build_ax_tree` (`ax.rs:460`). Design the D1 helper around that
  (do not restructure the tree builder to fit the locator).
- `bidi_locate_nodes`'s doc comment (~480) must be updated with the
  new arm; the stale "no accessibility tree" sentence goes.
- Matrix: `docs/TEST_CAPABILITY_MATRIX.md` — the locateNodes
  accessibility row (currently NOT_IMPLEMENTED) → VERIFIED after the
  gate passes. Builder updates the matrix + state file together.
- Logs: `~/workspace/m164-logs/` (copy ALL drivers from
  `~/workspace/m163-logs/` — battery, regressions (+ resume), raw,
  gate3, jscompat — and update the hardcoded `L=` in EVERY one
  BEFORE the first run; diff all of them against the M163 copies).
  The M163 lesson applies: create the log dir BEFORE redirecting.
- Binaries: `~/workspace/m164-logs/veyra-debug-m164` +
  `veyra-release-m164`; record shas in
  `~/workspace/m164-logs/binary-shas.txt`. Build debug AND release
  and verify BOTH shas before gating (M163 §4.11 trap — 9 scripts
  use the release binary).

## §5. Files and logs

- Plan: this file. Eval: `docs/BIDI_ACCESSIBILITY_EVALUATION.md`
  (§§0–6 builder; §7 parent — DO NOT write §7).
- Gates: `crates/veyra-bidi/tests/client/raw-bidi-locate-nodes.mjs`
  (updated) + `puppeteer-locate-nodes-accessibility-bidi.mjs` (new).
- Code: `crates/veyra-engine-api/src/bidi_nodes.rs` (arm +
  `InvalidSelector`), `crates/veyra-engine-api/src/ax.rs` (D1 helper),
  `crates/veyra-bidi/src/protocol.rs` (`INVALID_SELECTOR`),
  `crates/veyra-bidi/src/dispatch.rs` (mapping + parse tightening).
- Logs `~/workspace/m164-logs/`: battery, regressions (231), raw,
  gate3, jscompat, lib, matrix-check, CDP count (expect 92/16
  unchanged), `binary-shas.txt`.

## §6. Acceptance (builder-measured, all on the M164 build)

- Puppeteer gate 16/16 (checks 15–16 are the Puppeteer ones; checks
  1–14 are raw-WS) — state the per-driver split in the report.
- Raw gate `raw-bidi-locate-nodes.mjs` green end to end (all 11
  steps, incl. the updated step 5).
- Negctl vs M163 binary: 0/16 (or the §3 warning applies — record
  per-check).
- M153 gate 44/44; M163 gate 13/13 (no regression in the AX tree or
  its events — the D1 helper shares their code).
- Battery 1841/1861/1841/66 + TND 103/47 identical set + fuzz
  2000/2000 + M11 ✓✓ + cross-check 5712.
- Regressions **231/231** effective (230 + the new Puppeteer gate).
- Raw 17/17; Gate 3 23/23; jscompat 80/0/0 + 80/0/0 + 6/6;
  lib 309/309 (+ new unit tests counted in the total — state the
  new total); matrix 189 agree (accessibility row flipped);
  CDP 92/16 unchanged.
- Eval doc §§0–6 + §4 (defects/deviations, if any) complete;
  §7 untouched.
- Brevity guard: ALL long output goes to log files in
  `~/workspace/m164-logs/`; the report-back to the parent is ONE
  concise message (shas, per-suite tallies, nothing else).
