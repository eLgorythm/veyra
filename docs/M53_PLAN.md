# M53 — BiDi `browsingContext.locateNodes`

**Status: DONE — verified by parent 2026-11-10 ~10:50 WIB
(see `docs/LOCATE_NODES_EVALUATION.md` §7). Build complete.
Authorized by El's chain "Lanjutkan
semua gap nya" (2026-11-10 03:34:10 WIB) — M53 is next
after M52 in that chain.**

## §0. Audit (parent, verified from source)

### What is unbuilt

`browsingContext.locateNodes` returns "unknown method"
today — pinned by the dispatch unit test
`unknown_method_is_an_error_not_a_success`
(dispatch.rs:2049), which MUST be updated by this
milestone. There is NO `sharedId` infrastructure anywhere
in the BiDi crate, and NO `script.disown`.

### The client contract (puppeteer-core 25.16.0, read from
`crates/veyra-bidi/tests/client/node_modules/`)

- `BrowsingContext.locateNodes(locator, startNodes)` sends
  `browsingContext.locateNodes { context, locator,
  startNodes? }` and returns `result.nodes` — an array of
  `NodeRemoteValue`s. `Frame.locateNodes(element, locator)`
  passes `[element.remoteValue()]` as `startNodes`.
- **Puppeteer 25.16.0 calls `locateNodes` in exactly TWO
  places** — and NEITHER is `page.$`:
  1. `Frame.frameElement()` — locator `{type: 'context',
     value: {context: frameId}}` (find the `<iframe>`
     element owning a child frame).
  2. `ElementHandle.queryAXTree(name, role)` — locator
     `{type: 'accessibility', value: {role, name}}`.
- `page.$` / `$$` / `$eval` / `$$eval` do NOT use
  `locateNodes`: `#document()` is
  `mainRealm().evaluateHandle(() => document)`, then
  `document.$(selector)` runs in-page `querySelector`
  via `script.callFunction` with the document `{handle}`.
  **That DOM selector flow over BiDi was NEVER TESTED**
  (M22 note) — M53's Puppeteer gate tests it for the
  first time.
- `BidiElementHandle.from(value, realm)` wraps the
  RemoteValue verbatim; `remoteValue()` returns it
  unchanged — so a `startNodes` entry carries whatever
  the handle was created from: `{type: 'node', sharedId,
  value}` from locateNodes, or `{type: 'object', handle}`
  from evaluateHandle. **The server's startNodes resolver
  must accept BOTH shapes** (`sharedId` primary,
  `handle` fallback).
- `Realm.disown(handles)` sends `script.disown {target,
  handles}` — Puppeteer calls it when disposing handles.
  Veyra has no `script.disown`.
- The wire `SharedReference` is `{sharedId, handle?}`;
  Puppeteer passes the whole NodeRemoteValue (extra
  `type`/`value` fields) — the server must read
  `sharedId`/`handle` and ignore the rest.

### The spec shapes (webdriver-bidi-protocol, same tree)

- Locator = `css {value: string}` | `xpath {value:
  string}` | `innerText {value, ignoreCase?,
  matchType?: 'full'|'partial', maxDepth?}` |
  `accessibility {name?, role?}` | `context {context}`.
  There is NO `id` locator type in this spec version.
- NodeRemoteValue = `{type: 'node', sharedId?,
  handle?, internalId?, value?: NodeProperties}` where
  NodeProperties = `{nodeType, childNodeCount,
  attributes?, children?, localName?, mode?,
  namespaceURI?, nodeValue?, shadowRoot?}`.
- `locateNodes` params: `{context, locator,
  maxNodeCount?, serializationOptions?,
  startNodes?}`. `serializationOptions` =
  `{maxDomDepth?, maxObjectDepth?,
  includeShadowTree?}` — `maxDomDepth` controls
  `children` in NodeProperties (default 0 → no
  children).
- Error codes needed all EXIST in `protocol.rs`:
  `invalid argument`, `no such browsing context`,
  `no such handle`, `unsupported operation`.

### What the engine already has (and the gaps)

- **CSS:** the FULL selector engine is
  `matches_selector_str` via `select_descendants` in
  bindings.rs:1105 (descendants, document order, O(n)
  parses — known M7 inefficiency). `Document::
  query_selector_all_simple` is a SUBSET — do NOT use
  it for locateNodes. **Reuse the full engine so driver
  CSS == in-page CSS.**
- **innerText:** the M48 style-aware getter exists —
  reuse it for the innerText locator (full = equality,
  partial = contains, `ignoreCase` folds case,
  `maxDepth` limits the search depth).
- **Node identity:** `NodeRef = Rc<RefCell<Node>>`,
  NO numeric id on `Node`. CDP M27 mints its own ids.
  The BiDi store must mint `sharedId`s keyed by node
  identity (`Rc::ptr_eq`).
- **No XPath anywhere** in Rust → xpath locator =
  honest `unsupported operation`.
- **No iframes** (`iframe` appears only in the
  serializer's raw-text tag list); `getTree` returns
  `"children": []` always. The `context` locator can
  therefore never match anything in Veyra: a valid
  context id returns `{nodes: []}` (a top-level context
  has no owning element — the honest empty result);
  an unknown context id → `no such browsing context`.
- **No accessibility tree** → accessibility locator =
  honest `unsupported operation`.
- **No shadow DOM** → `shadowRoot` omitted/null,
  `includeShadowTree` accepted and ignored.
- `script.evaluate` returns DOM nodes as
  `{type: 'object', handle}` (the Boa object id) —
  NEVER `{type: 'node'}`. `maybe_serialize_result`
  (dispatch.rs:394) attaches a REAL resolvable handle.
- `CallArgument` (veyra-js runtime.rs:107) =
  `Value | ObjectId | Json`. A node-by-sharedId needs
  a NEW variant resolved ENGINE-side (the server only
  ever holds the string). `local_value_to_call_arg`
  (dispatch.rs:498): `{handle}` → ObjectId, primitives
  → Value, composites → Json — needs a
  `{type: 'node', sharedId}` case. `script.callFunction`
  `this` must accept a node reference too (today:
  `{handle}` or absent — dispatch.rs:1645).
- The BiDi server is a thin front-end on the SAME
  `EngineActor` the CDP server uses
  (`veyra_devtools::actor`; server.rs:38) — new
  `EngineCommand` variants, same shape as M52's
  `NavigateToHistoryEntry` / `GetNavigationHistory`
  (actor.rs:821/837).

### The store lifecycle (the M47 lesson, decided here)

The node store lives in the ENGINE, per tab, inside
`TabJs` (alongside the DOM registry) — so it dies with
the runtime on navigation / tab close (M41), and can
never hold a dead document root past its realm. It
holds **WEAK** refs (`Weak<RefCell<Node>>`): a lookup
upgrades the weak ref; a dead upgrade → `no such
handle` (a stale sharedId is an honest error, not a
resurrection). Minted ids: `"shared-<tab>-<n>"`
(counter per tab). `script.disown` drops the named
sharedIds from the store (unknown id → `no such
handle`); the underlying Boa ref is freed at realm
teardown — the disown drops the BiDi-level mapping
immediately, the Boa-side release is best-effort and
documented as such (the `__veyra_refs` root is traced
by the runtime's GC; there is no single-ref release
today).

## §1. Design

### Engine (NEW)

- `TabJs` gains the node store (sharedId → Weak node,
  counter). Mint on locate; resolve for callFunction
  args / `this` / startNodes; drop on runtime drop
  (automatic — no explicit invalidation code).
- `Engine::bidi_locate_nodes(tab_id, locator) ->
  Result<Vec<BidiNode>, String>` — the query runs on
  the engine thread against the live DOM tree:
  - `css`: `select_descendants` semantics (full
    engine) from the document root, or from each
    resolved startNode's subtree (descendants,
    excluding the start node itself — same as
    `querySelectorAll`). Invalid selector →
    `invalid argument` (the engine's SyntaxError
    mapped, never a silent empty result).
  - `innerText`: walk elements (document order,
    depth ≤ `maxDepth` when given), match each
    element's M48 `innerText` (full = equality,
    partial = contains; `ignoreCase` folds both
    sides). No match → `{nodes: []}`.
  - `context`: `{nodes: []}` for a valid context id
    (no sub-frames exist); the unknown-context check
    happens before the locator dispatch.
  - `xpath` / `accessibility`: `unsupported operation`
    with a message naming the missing capability.
  - Unknown locator `type` → `invalid argument`.
  - `maxNodeCount`: cap AFTER matching, document
    order. Absent = all matches.
  - `startNodes`: resolve each entry (`sharedId`
    first, `handle` fallback — the handle resolves
    through the DOM registry to its node, same lookup
    M27's `resolveNode` uses); unknown sharedId →
    `no such handle`; a node whose tab ≠ the target
    context → `invalid argument`.
- NodeProperties serialization (engine-side):
  `nodeType`, `childNodeCount`, `attributes` (elements
  only, the attribute map), `localName` (elements),
  `namespaceURI` (M48 — the XHTML namespace for HTML
  elements), `nodeValue` (text/comment), `children`
  only when `maxDomDepth > 0` (each child a full
  NodeRemoteValue, recursively to that depth),
  `shadowRoot` omitted (no shadow DOM).
- Each returned node: `{type: 'node', sharedId,
  handle?, value: NodeProperties}` where `handle` is
  the `__veyra_refs` id of the node's JS wrapper
  (via the existing wrap/registry lookup — mint the
  wrapper on demand, same function the bindings use).
- New `CallArgument` variant for a node-by-sharedId,
  resolved on the engine thread via the tab's node
  store → wrapper object (then the existing ObjectId
  path). Unknown sharedId in an arg or `this` →
  `no such handle`.
- `Engine::bidi_disown(tab_id, handles)` — drop the
  named sharedIds (and, for `{handle}` entries, drop
  the BiDi-level mapping only — see §0 lifecycle).

### Actor + server (NEW)

- `EngineCommand::BidiLocateNodes { target_id,
  locator, reply }` + `EngineCommand::BidiDisown {
  target_id, handles, reply }` (actor.rs, same shape
  as M52's history commands); actor methods
  `bidi_locate_nodes` / `bidi_disown`.
- `browsingContext.locateNodes` arm (dispatch.rs):
  parse `{context, locator, maxNodeCount?,
  serializationOptions?, startNodes?}`; unknown
  context → `no such browsing context`; delegate to
  the actor; reply `{nodes: [...]}`.
- `script.disown` arm (dispatch.rs): parse `{target,
  handles}` (each a SharedReference — accept
  `sharedId` and/or `handle`); delegate; reply `{}`.
- `local_value_to_call_arg`: add the
  `{type: 'node', sharedId}` case (before the
  `handle`-first check only if the value's `type`
  is `'node'` — a NodeRemoteValue carrying BOTH
  takes the existing handle path, which is
  equivalent). `script.callFunction` `this` accepts
  a node reference the same way.

### §1.3 Tiers

- **Tier 1 (gated, must land):** `locateNodes` (css +
  innerText + context; xpath + accessibility →
  `unsupported operation`), the engine node store
  (Weak, per-tab), NodeProperties serialization,
  `maxNodeCount`, `startNodes` (both shapes),
  `script.disown`, callFunction/evaluate arg + `this`
  resolution for `{type: 'node', sharedId}`.
- **Tier 2 (include if straightforward, else a named
  follow-up recorded in the eval — do NOT let it block
  the headline):** `script.evaluate` returning
  `{type: 'node', sharedId}` (with `handle`) for DOM
  node results instead of `{type: 'object', handle}`
  — the spec-correct shape; makes `page.$` handles
  carry sharedIds directly.
- **OUT (named follow-ups, do NOT fold in):** an XPath
  engine, an accessibility tree, iframes / sub-frames
  (so the `context` locator stays empty), shadow DOM,
  `script.disown` releasing the Boa-side ref
  immediately, bfcache-adjacent node persistence.

## §2. Gates

Post-M52 baselines: default **972**, real-text **992**,
no-default (M51 sense — see the M52 correction: a
second default run by feature unification; true
no-default `-p veyra-engine-api` alone is 67/37 and is
NOT a baseline) **972**, stub **24**, paint **36**,
bidi **36**, devtools **106**. M11 hashes unchanged.
Fuzz 2000/2000.

- **Gate 0 — Rust:** node store mint/resolve/drop on
  navigation (a sharedId from before a navigation →
  `no such handle`); css results AGREE with in-page
  `querySelectorAll` on the same fixture (same node
  set, same order — the two paths must never diverge);
  innerText full/partial/ignoreCase/maxDepth;
  context locator → empty; unknown context → error;
  unknown locator type → `invalid argument`; invalid
  css → `invalid argument`; xpath/accessibility →
  `unsupported operation`; disown drops the id
  (resolve after → `no such handle`); maxNodeCount
  caps; startNodes scoping (a match outside the
  subtree is NOT returned); NodeProperties shape
  (nodeType 1, localName, attributes, childNodeCount,
  namespaceURI).
- **Gate 1 — Puppeteer (NEW `crates/veyra-bidi/tests/
  client/puppeteer-locate-nodes-bidi.mjs`):** the REAL
  client gate — the DOM selector flow, never tested
  before: (1) `page.$('#x')` → ElementHandle →
  `evaluate(el => el.textContent)`; (2) `page.$$('li')`
  → 3 handles, in order; (3) `page.$eval` /
  `page.$$eval`; (4) `page.$` with `::-p-text(...)`
  (PQueryHandler in-page path); (5)
  `page.mainFrame().frameElement()` → `null`
  (top-level has no owning element); (6)
  `elementHandle.evaluate` on a `page.$` result
  (the handle round-trips through callFunction);
  (7) `queryAXTree` FAILS with an error (assert the
  throw, not a hang — accessibility is unbuilt).
  Exit 0 iff all pass. NOTE (honest scoping):
  Puppeteer never sends a css/xpath/innerText
  `locateNodes` call, so the css/innerText proof
  lives in Gate 2, not here — Gate 1 proves the
  handle flow `page.$` actually uses.
- **Gate 2 — raw BiDi (NEW `crates/veyra-bidi/tests/
  client/raw-bidi-locate-nodes.mjs`):** direct
  `browsingContext.locateNodes`: css matches + order
  + `maxNodeCount`; invalid css → `invalid argument`;
  innerText full/partial/ignoreCase/maxDepth;
  context → `{nodes: []}`; xpath → `unsupported
  operation`; accessibility → `unsupported operation`;
  unknown context → `no such browsing context`;
  unknown locator type → `invalid argument`;
  startNodes scoping; sharedId round-trip
  (locate → `script.callFunction` with
  `{type:'node', sharedId}` as arg AND as `this` →
  returns the node's text; `script.disown` → reuse
  fails `no such handle`); `serializationOptions`
  `maxDomDepth` 0 vs 1 (children absent vs present);
  NodeProperties shape.
- **Gate 3 — battery + regressions + fuzz:** full
  battery (deltas only for the new tests), M11 style +
  geometry hashes, `./target/release/veyra fuzz
  --iterations 2000 --seed 42` → 2000/2000, 0 panics;
  regressions **15/15 Gate 1** + **24/24 Gate 2** +
  BiDi (`puppeteer-contexts-bidi`, `puppeteer-test-bidi`,
  `puppeteer-test-mo`, `puppeteer-test-window-events`)
  + early-DCL (CDP + Playwright) + preload + intercept
  + indexeddb + history gates. Temp instrumentation
  (if any) uses the `[m53-…]` prefix and is removed +
  `grep -rn "m53-" crates/` = 0 before and after the
  gates. The dispatch unit test pinning locateNodes →
  "unknown method" MUST be updated (it asserts the old
  behavior).

## §3. Delivery

- Eval doc: NEW `docs/LOCATE_NODES_EVALUATION.md` §§1–6
  (same shape as the per-milestone evals); parent
  writes §7 after independent verification.
- Flip this plan to DONE after the parent's DONE decision.
- `ENGINE_DECISIONS.md` §61, `ARCHITECTURE.md` §3.56,
  `ROADMAP.md` M53 entry, `COMPATIBILITY.md` (BiDi row
  + Playwright row M53 note), MEMORY.md + GOAL.md,
  goal entry.
- Report to El in Indonesian, measured numbers only,
  then continue the chain (M54 global Element/HTML* +
  `document.createRange`) without waiting for a new tap.

## §4. Out of scope (do NOT fold in)

- An XPath engine (xpath stays `unsupported operation`).
- An accessibility tree (accessibility stays
  `unsupported operation`).
- Iframes / sub-frames (the `context` locator stays
  empty; `getTree` children stay `[]`).
- Shadow DOM (`shadowRoot` stays absent).
- Immediate Boa-side ref release in `script.disown`
  (mapping-only release, documented).
- Any change to the cascade, layout, cookies, storage,
  interception, IndexedDB, navigation history, or the
  CDP DOM domain.
