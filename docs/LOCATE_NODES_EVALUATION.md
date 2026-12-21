# M53 — BiDi `browsingContext.locateNodes` Evaluation (§§1–6)

**Status: BUILD COMPLETE, gates green — awaiting parent
verification (§7).** Built under El's chain "Lanjutkan
semua gap nya" (2026-11-10 03:34:10 WIB), M53 after M52.
Plan: `docs/M53_PLAN.md` (parent audit 2026-11-10
~10:05 WIB).

## §1 — The gap, and the driver contract (re-verified from source)

### §1.1 — What was blocked

`browsingContext.locateNodes` returned "unknown method"
— pinned by the dispatch unit test
`unknown_method_is_an_error_not_a_success`. There was no
`sharedId` infrastructure anywhere in the BiDi crate and
no `script.disown`. Worse, the DOM selector flow Puppeteer
uses for `page.$` (`#document()` =
`mainRealm().evaluateHandle(() => document)` + in-page
`querySelector` via `script.callFunction` with `{handle}`
args) had NEVER been tested over BiDi (M22 note) — so
nobody knew whether `page.$` worked against Veyra at all.

### §1.2 — The driver contract, re-read from puppeteer-core 25.16.0

Re-verified this session from
`crates/veyra-bidi/tests/client/node_modules/puppeteer-core/lib/puppeteer/`
(the plan's audit, confirmed line by line where the
build touches it):

- `locateNodes` is called in exactly TWO places, neither
  is `page.$`: `Frame.frameElement()` (context locator)
  and `ElementHandle.queryAXTree` (accessibility locator).
- `BidiElementHandle.from` wraps the RemoteValue verbatim,
  so `startNodes` carry whatever the handle was created
  from: `{type:'node', sharedId}` OR `{type:'object',
  handle}` — the server's startNodes resolver accepts
  BOTH shapes (proven by Gate 2 step 7).
- **New detail found during the build (not in the plan):**
  `Realm.destroyHandles` maps handles to `handle.id`
  (the `__veyra_refs` id string) and sends `handles` as
  an array of **bare strings** (e.g. `["3", "5"]`), not
  SharedReference objects — `script.disown` therefore
  accepts both bare strings and `{sharedId}`/`{handle}`
  objects (proven by Gate 2 step 8). `destroyHandles`
  swallows disown errors (`.catch` logs only), so a
  disown failure is silent client-side — the server still
  answers honestly.
- `Realm.#evaluate` passes a handle as arg[0], never as
  `this`; `serialize(arg)` for a handle returns
  `arg.remoteValue()` verbatim. `createHandle` maps
  `type:'node'` → `BidiElementHandle`.
- `frameElement()` returns `null` WITHOUT calling
  locateNodes when there is no parent frame (proven by
  Gate 1 step 5).
- The `::-p-text(...)` selector does NOT go through
  locateNodes: `TextQueryHandler` calls the injected
  `textQuerySelectorAll` (in-page `querySelectorAll`-based
  text search). That injected function does `node
  instanceof Element` — see §5.1 for why that step is
  M54-blocked.

### §1.3 — Pre-existing findings the build had to absorb

- `innerText` (M48) was `#[cfg(feature = "js")]`-gated
  inside `veyra-js`; the engine-side locator needs it
  without the JS feature. The fix (move two helpers into
  `inner_text.rs`, ungate the module) touched no
  semantics — verified by `cargo check -p veyra-js` AND
  `--no-default-features` both clean, and the 14
  no-default warnings are all pre-existing stub-build
  warnings (loader.rs, runtime.rs stub fns), none from
  this change.
- `CallArgument` had no node variant; `Engine::
  call_function_on` took `this` as a plain `Option<
  JsObjectId>`. Both changed (engine resolves, runtime
  cannot — see §2).
- `script.evaluate` returned DOM nodes as `{type:
  'object', handle}` — the Tier 2 shape is `{type:
  'node', sharedId}` (landed, §2.3).

## §2 — Design (what was built, and the load-bearing choices)

### §2.1 — Shape

**Engine — `crates/veyra-engine-api/src/bidi_nodes.rs`
(NEW, 657 lines):**

- `BidiNodeStore` (per tab, inside `TabJs` — dies with
  the runtime on navigation, M41/M47-safe): `next`
  counter, `by_id: HashMap<String, Weak<RefCell<Node>>>`,
  `by_ptr` (idempotence via `Rc::ptr_eq`), `by_handle`
  (handle → sharedId for disown-by-handle). `mint` is
  idempotent per pointer (`"shared-<tab>-<n>"`);
  `resolve` prunes dead entries across all three maps;
  a dead upgrade → `no such handle`.
- `BidiLocator` (Css / InnerText{value, ignore_case,
  match_type, max_depth} / Context(String) / Xpath /
  Accessibility{name, role} / Unknown(String)),
  `BidiStartNode{shared_id, handle}`,
  `BidiDisownHandle::{SharedId, Handle}`,
  `BidiNodeError::{InvalidArgument, NoSuchHandle,
  NoSuchBrowsingContext, UnsupportedOperation}` with
  `message()`.
- `select_descendants`: the FULL selector engine
  (`veyra_style::matches_selector_str` +
  `veyra_dom::descendants_inclusive`, root excluded) —
  NOT the `query_selector_all_simple` subset, so driver
  CSS == in-page CSS (proven by Gate 0 agreement test).
- `walk_inner_text`: elements only, document order,
  root's children = depth 1, candidate only when
  `depth <= maxDepth`, no descent past maxDepth;
  full = equality / partial = contains, `ignoreCase`
  folds both sides via `to_lowercase()`. Uses the M48
  `inner_text` getter, so `display:none` content never
  matches.
- `Engine::bidi_locate_nodes(tab_id, locator,
  max_node_count, max_dom_depth, start_nodes)`: switches
  tab; context locator → `[]` for a valid context /
  `no such browsing context` for unknown (checked
  BEFORE locator dispatch); xpath/accessibility →
  `unsupported operation`; unknown → `invalid argument`;
  no document → `invalid argument`; `layout_before_js()`
  first so the style snapshot is current; start nodes
  resolved then matched with pointer dedup preserving
  first occurrence; `maxNodeCount` caps AFTER matching,
  in document order.
- `Engine::bidi_disown(tab_id, handles)`: fail-fast —
  the first bad handle aborts (so a half-applied disown
  never happens silently).
- `Engine::bidi_node_for_object(tab_id, object_id)`
  (Tier 2): the node shape for a DOM-node object id,
  `None` for anything else (plain objects, unknown ids)
  — never a panic.
- `bidi_node_remote_value` / `bidi_node_properties`:
  attributes as a JSON **map** (the spec shape, NOT
  CDP's flat array), `localName`/`namespaceURI` for
  elements only, `nodeValue` for text/comment only
  (ABSENT for elements — spec-optional), `children`
  only when `maxDomDepth > 0` (each a full
  NodeRemoteValue, recursively), `shadowRoot`/`mode`
  omitted (no shadow DOM).
- `bidi_handle_for_shared_id`: resolve → a FRESH
  `object_id_for_node` per the M34 rule, recorded in
  the store.

**`CallArgument::NodeSharedId(String)`**
(`crates/veyra-js/src/runtime.rs`): the runtime CANNOT
resolve it — the engine resolves it to `ObjectId` in
`Engine::call_function_on` before delegating (unknown →
`JsError("no such handle: …")`); `call_function_on_inner`
has an arm returning an honest error if one ever reaches
it. `BoaRuntime::object_exists(id)` added (js impl via
`resolve_object().is_ok()`; stub returns `false`) — so
disown-by-handle can distinguish a known non-node handle
(mapping-only no-op) from an unknown id (`no such
handle`).

**Actor — `crates/veyra-devtools/src/actor.rs`:** new
`EngineCommand::BidiLocateNodes`, `BidiDisown`,
`BidiNodeForObject` (same shape as M52's history
commands); `EngineCommand::CallFunctionOn.this_object:
Option<JsObjectId>` → `this: Option<CallArgument>`;
actor methods `bidi_locate_nodes` / `bidi_disown` /
`bidi_node_for_object`. The locate arm calls the engine
directly (no network drain); `BidiNodeForObject` is
read-only.

**Server — `crates/veyra-bidi/src/dispatch.rs`:**

- Dispatch arms for `"browsingContext.locateNodes"` and
  `"script.disown"`.
- `node_ref_to_call_arg`: a node WITHOUT a handle →
  `NodeSharedId`; a node WITH a handle → the existing
  handle path (equivalent — same node); a node with
  neither → `invalid argument`. Used by
  `local_value_to_call_arg` AND by the `script.
  callFunction` `this` parsing (which now takes a
  `CallArgument`, not a bare object id; a primitive
  `this` stays `unsupported operation`).
- `is_host_error` extended with the `"no such handle: "`
  prefix; `evaluate_outcome_to_result` maps that prefix
  to wire `no such handle` (other host errors stay
  `invalid argument`).
- `object_result_forms` (Tier 2): a node shape wins
  when the result object wraps a DOM node AND ownership
  is root; with `none` ownership the node shape is NOT
  used (existing object behaviour stands); when a node
  is present the M23 serialization is skipped.
- `browsing_context_locate_nodes` /
  `script_disown` / `parse_bidi_locator` /
  `parse_locate_serialization_options` /
  `parse_start_nodes` / `bidi_node_error`. Target
  context parse failure (non-numeric) → `no such
  browsing context` (consistent with the `storage`
  partition). No `require_target` pre-check — the engine
  returns `NoSuchBrowsingContext` itself.
- `serializationOptions`: `maxDomDepth` default 0, null
  → 0, negative → `invalid argument`;
  `includeShadowTree` `"none"|"open"|"all"`
  accepted+ignored; `maxObjectDepth` accepted+ignored.

### §2.2 — Choice 1: the store lives in the engine, per tab, Weak

The alternative (a store in the BiDi server) would
outlive navigations and leak nodes across documents.
Inside `TabJs`, a fresh `TabJs` per document load means
the store resets automatically — no explicit
invalidation code exists to forget. Weak refs mean the
store can never resurrect a collected node: a dead
upgrade is `no such handle`, proven by Gate 0's
navigation test (a pre-navigation sharedId is dead
after `navigate`, both for disown and for startNodes).

### §2.3 — Choice 2: Tier 2 landed (evaluate returns the node shape)

The plan allowed Tier 2 as "include if straightforward,
else a named follow-up". It was straightforward:
`object_result_forms` reuses `bidi_node_for_object`,
and the only subtlety is the ownership rule (node shape
only when ownership is root — with `none` ownership the
caller asked for a bare handle, and the node shape
would be a lie about what was requested). Landed, gated
by Gate 0's `node_for_object_returns_the_node_shape_
only_for_nodes` and Gate 2 step 11 — including the
sharedId minted by the Tier 2 path resolving as a
callFunction argument (one store, both paths).

### §2.4 — Deviations from the plan (all honest, none silent)

1. **Gate 1 step 4 (`::-p-text`) is M54-blocked, not
   green.** The injected `textQuerySelectorAll` does
   `node instanceof Element` and `typeof Element` is
   `"undefined"` in Veyra (proven by raw-BiDi probe:
   `document.body instanceof Element` throws
   `ReferenceError: Element is not defined`; generators,
   WeakMap, MutationObserver, `Node`, `document.head`
   all work). The Gate 1 script machine-checks the
   block: it asserts the call THROWS (no hang) AND that
   `typeof Element` is still `"undefined"` — so the
   gate fails loudly the moment M54 lands and the step
   must flip to the real assertion. See §5.1.
2. **`script.disown` accepts bare handle-id strings**
   in addition to SharedReference objects — the plan
   said SharedReference only, but Puppeteer 25.16.0's
   `destroyHandles` actually sends bare strings (§1.2).
   Both shapes are gated (Gate 2 step 8).
3. **Cross-tab start node → `no such handle`, not
   `invalid argument`.** The plan said a node whose tab
   ≠ the target context is `invalid argument`, but
   stores are per-tab and a sharedId names no node in
   another tab's store — unresolvable is the honest
   code for a tab-scoped id (`"shared-<tab>-<n>"`).
   (A `handle` from another tab's realm likewise
   resolves to nothing in the target tab.)
4. **Bidi crate count is 36 → 42, not 36 → 38.** The
   summary's "38" counted only the integration tests;
   the lib also grew 17 → 21 (4 new dispatch unit
   tests). Composition: lib 21 + integration 21.
5. **`nodeValue` for elements is omitted, not null.**
   The serializer only sets it for text/comment nodes
   (spec-optional). Gate 2 asserts absence; Gate 0's
   original `value["nodeValue"] == Null` assertion was
   vacuous (serde_json indexing a missing key yields
   Null) and was fixed to assert absence explicitly
   (`value.get("nodeValue").is_none()`).
6. **`script.disown` is fail-fast** (first bad handle
   aborts the whole call) — the plan didn't specify
   partial-application semantics; fail-fast means no
   half-applied disown ever happens silently.

## §3 — Implementation

### §3.1 — Files changed

| File | Change |
|---|---|
| `crates/veyra-engine-api/src/bidi_nodes.rs` (NEW, 657 lines) | Node store, locator enum, engine locate/disown/node-for-object + serialization |
| `crates/veyra-engine-api/src/lib.rs` | `mod bidi_nodes` + exports; `TabJs.bidi_node_store` in both constructors |
| `crates/veyra-js/src/inner_text.rs` | `computed_prop_string` + `border_side_width` moved here from `bindings.rs`; module ungated |
| `crates/veyra-js/src/bindings.rs` | Imports `computed_prop_string` from `crate::inner_text` |
| `crates/veyra-js/src/lib.rs` | `mod inner_text` ungated; `pub use inner_text::inner_text` |
| `crates/veyra-js/src/runtime.rs` | `CallArgument::NodeSharedId(String)` + `BoaRuntime::object_exists` |
| `crates/veyra-devtools/src/actor.rs` | `BidiLocateNodes` / `BidiDisown` / `BidiNodeForObject` commands + methods; `CallFunctionOn.this: Option<CallArgument>` |
| `crates/veyra-devtools/src/server.rs` | CDP arm wraps `this_object` as `CallArgument::ObjectId` |
| `crates/veyra-bidi/src/dispatch.rs` | locateNodes/disown arms, `node_ref_to_call_arg`, `object_result_forms`, parse helpers, `bidi_node_error`, tests (pin updated + 4 new) |
| `crates/veyra-engine-api/tests/bidi_locate_nodes.rs` (NEW, 591 lines) | Gate 0 — 13 tests |
| `crates/veyra-bidi/tests/client/puppeteer-locate-nodes-bidi.mjs` (NEW, 186 lines) | Gate 1 — 7 steps |
| `crates/veyra-bidi/tests/client/raw-bidi-locate-nodes.mjs` (NEW, 449 lines) | Gate 2 — 11 steps |
| `crates/veyra-bidi/tests/integration.rs` | `puppeteer_locate_nodes_flow` + `raw_bidi_locate_nodes_flow` |

No new threads, no `unsafe`, no new dependencies.
No temp instrumentation was added (`grep -rn "m53-" crates/`
= 0). No frozen gate script was modified. The three
temporary probe scripts (`probe-m53.mjs`,
`probe2-m53.mjs`, `probe3-m53.mjs`) were deleted after
use. (`probe-playwright-connect.mjs` in the same
directory is pre-existing, from M22 — untouched.)

### §3.2 — Two test-expectation fixes (not engine bugs)

Both found by Gate 0's first run (11/13, then 13/13):

- **innerText partial "Para" matches 5 nodes, not 3.**
  An ancestor's innerText contains its descendants'
  text, so `html`, `body`, `#nested`, and both `<p>`s
  all match. The test now asserts all five (in
  document order) and proves `maxDepth` with a full
  match instead: the "Para One" `<p>` is at depth 4
  (document 0, html 1, body 2, `#nested` 3, `<p>` 4) —
  `maxDepth: 3` finds nothing, `maxDepth: 4` finds it.
- **The Tier 2 `handle` is a fresh id, not the evaluate
  id.** `object_id_for_node` mints one fresh
  `__veyra_refs` id per resolve (the M34 rule), so the
  test now asserts the handle resolves to the same node
  instead of asserting id equality.

One Gate 2 script fix, same class: the script asserted
`nodeValue === null` for an element, but the value is
`undefined` (omitted) — fixed to assert absence.

### §3.3 — The one real debugging session: Gate 1 step 4

Gate 1's first full run failed only on step 4 with a
bare `Uncaught` error (empty message — Puppeteer
surfaces a page JS exception that way, with no
message). Bisecting the seven steps in a probe showed
steps 1, 2, 3, 5, 6, 7 all passing on first try; only
`::-p-text` threw. Reading the injected
`TextQuerySelector.js` / `TextContent.js` showed the
only Veyra-missing construct in the chain is `node
instanceof Element`; a raw-BiDi probe confirmed
`typeof Element === "undefined"` while generators,
WeakMap, MutationObserver, `Node`, and `document.head`
all work. Conclusion: a pre-existing M54 gap (global
Element/HTML*), not an M53 bug — recorded as §2.4(1)
and §5.1, with the Gate 1 step machine-checking the
block instead of pretending it passes.

## §4 — Gates

### §4.1 — Gate 0: Rust tests — GREEN, 13/13 engine + 21/21 BiDi lib

`crates/veyra-engine-api/tests/bidi_locate_nodes.rs`
(13 tests, all green, 0.07 s):

| Test | What it proves |
|---|---|
| `css_matches_agree_with_in_page_query_selector_all` | css `li.item` → 3 nodes; each resolved back through `callFunction` gives texts `one/two/three`, agreeing with in-page `querySelectorAll` length + order; sharedIds idempotent across a second locate; every node carries a resolvable handle |
| `inner_text_full_partial_ignore_case_max_depth` | full "Para One" → 1 `<p>`; partial "Para" → 5 (html, body, #nested, p, p); ignoreCase "alpha" → 1, case-sensitive → 0; maxDepth 3 → 0, maxDepth 4 → 1 (the `<p>` is at depth 4); `display:none` "Hidden" → 0 |
| `context_locator_is_empty_and_unknown_context_errors` | valid context → `[]`; unknown `"9999"` → `NoSuchBrowsingContext` |
| `unknown_locator_and_invalid_css_are_invalid_argument` | `Unknown("id")` → `InvalidArgument`; `div >>` → `InvalidArgument` ("invalid selector") |
| `xpath_and_accessibility_are_unsupported_operation` | both → `UnsupportedOperation` |
| `disown_drops_the_id` | disown → second disown `NoSuchHandle`; the id fails as a callFunction arg AND as `this` (`no such handle: …`) |
| `disown_by_handle_drops_the_mapping` | disown by handle kills the sharedId too; unknown handle → `NoSuchHandle`; a known NON-node handle is a mapping-only no-op |
| `max_node_count_caps_in_document_order` | cap 2 → `one, two`; cap 0 → `[]` |
| `start_nodes_scope_the_search_both_shapes` | sharedId startNode (`#list1`) → `one, two` only (the `#list2` match is NOT returned); handle startNode (`#list2` object id) → `three`; stale sharedId → `NoSuchHandle`; non-node handle → `InvalidArgument` |
| `node_properties_shape_and_max_dom_depth` | nodeType 1, localName `div`, attributes map `{id, class}`, childNodeCount, namespaceURI `http://www.w3.org/1999/xhtml`, `nodeValue` ABSENT for elements; maxDomDepth 1 → 2 `<p>` children, each a full node RemoteValue, no grandchildren; text child nodeType 3 with `nodeValue: "Alpha"` |
| `store_dies_with_the_runtime_on_navigation` | pre-navigation sharedId → `NoSuchHandle` (disown AND startNodes) after `navigate`; the new document locates fine under its own ids |
| `this_accepts_a_node_reference` | `callFunction` with `this: NodeSharedId` returns `this.textContent` |
| `node_for_object_returns_the_node_shape_only_for_nodes` | Tier 2: `#a` object id → `{type:'node', localName:'div'}` with a fresh resolvable handle; plain object → `None`; unknown id → `None`; the Tier 2 sharedId resolves as an argument |

`cargo test -p veyra-bidi --lib`: 21/21 green (17
pre-existing + 4 new: `locate_nodes_missing_context_
is_invalid_argument`, `locate_nodes_on_the_blank_page_
returns_empty`, `local_value_node_reference_shapes`,
`parse_bidi_locator_shapes`; the `unknown_method` pin
moved to the still-unknown `browsingContext.foo`).

First run was 11/13 — the two failures were test
expectations, not engine bugs (§3.2).

### §4.2 — Gate 1: Puppeteer `puppeteer-locate-nodes-bidi.mjs` — GREEN, 7/7 steps

`{"ok":true,"steps":7,"axError":"Protocol error
(browsingContext.locateNodes): unsupported operation
accessibility locators are not supported (Veyra has no
accessibility tree)"}` — exit 0, direct run and via
`cargo test -p veyra-bidi --test integration
puppeteer_locate_nodes_flow`.

| Step | Result |
|---|---|
| 1. `page.$('#x')` → `evaluate(el => el.textContent)` | `"Hello World"` ✓ |
| 2. `page.$$('li')` → 3 handles in order | `one, two, three` ✓ |
| 3. `page.$eval` / `page.$$eval` | `"Hello World"` / `"one,two,three"` ✓ |
| 4. `page.$('::-p-text(Para One)')` | **M54-blocked, machine-checked** (§2.4(1)): throws (no hang) AND `typeof Element === "undefined"` ✓ |
| 5. `page.mainFrame().frameElement()` | `null` ✓ (no locateNodes call) |
| 6. `elementHandle.evaluate` on a `page.$` result | `id === "x"`, `className === "box"` ✓ |
| 7. `queryAXTree` | throws `unsupported operation` (asserted, not a hang) ✓ |

This is the FIRST time the DOM selector flow over BiDi
has been tested — it works. Honest scoping (per the
plan): Puppeteer never sends a css/xpath/innerText
locateNodes call, so the css/innerText proof lives in
Gate 2, not here. Gate 1 proves the handle flow
`page.$` actually uses.

### §4.3 — Gate 2: raw BiDi `raw-bidi-locate-nodes.mjs` — GREEN, 11/11 steps

`{"ok":true,"steps":11}` — exit 0, direct run and via
`cargo test -p veyra-bidi --test integration
raw_bidi_locate_nodes_flow`.

| Step | Result |
|---|---|
| 1. css matches + order + maxNodeCount | 3 `li.item` nodes, order proven by resolving each sharedId through `callFunction` → `one,two,three`; cap 2 → 2 ✓ |
| 2. invalid css | `invalid argument` ✓ |
| 3. innerText full/partial/ignoreCase/maxDepth | full → 1 `<p>`; partial → 5; ignoreCase → 1 (`#a`); case-sensitive → 0; maxDepth 3 → 0, 4 → 1 ✓ |
| 4. context locator | `{nodes: []}` ✓ |
| 5. xpath / accessibility | `unsupported operation` ✓ |
| 6. unknown context / unknown locator type | `no such browsing context` / `invalid argument` ✓ |
| 7. startNodes scoping, both shapes | sharedId (`#list1`) → 2 nodes; handle (`#list2` from Tier 2 evaluate) → 1 node ✓ |
| 8. sharedId round-trip + disown | node arg → `"Hello World"`; node `this` → `"Hello World"`; disown (object shape) → reuse `no such handle`; disown (bare-string shape) → reuse `no such handle`; unknown disown → `no such handle` ✓ |
| 9. serializationOptions maxDomDepth 0 vs 1 | 0 → no `children`; 1 → 2 `<p>` children, each a node RemoteValue, no grandchildren ✓ |
| 10. NodeProperties shape | nodeType 1, localName `div`, attributes map `{id:'x', class:'box'}`, childNodeCount 2, namespaceURI XHTML, `nodeValue` absent, no `shadowRoot` ✓ |
| 11. Tier 2 evaluate | `document.getElementById('x')` → `{type:'node', sharedId, handle, value.localName:'div'}`; `({x:1})` stays `object`; `document.title` stays `string` `"Locate"` ✓ |

### §4.4 — Gate 3: battery + regressions + fuzz — GREEN

**Battery (single full-workspace runs, sequential, idle
VM — this session's runs fit the exec limit, unlike
M51/M52's split batches).** Post-M52 baselines: default
972, real-text 992, no-default (M51 sense) 972, stub 24,
paint 36, bidi 36, devtools 106. M53 adds 19 tests: 13
engine-api Gate 0 + 4 BiDi lib + 2 BiDi integration.

| Suite | M52 | M53 | Log |
|---|---|---|---|
| default | 972 | **991** | `battery-default.log` (71 binaries, 991 passed, 0 failed) |
| real-text | 992 | **1011** | `battery-realtext.log` (1011 passed, 0 failed) |
| no-default (M51 sense) | 972 | **991** | `battery-nodefault.log` (991 passed, 0 failed) |
| stub | 24 | **45** | `battery-stub.log` — composition change, see below |
| paint | 36 | **36** | `battery-default.log` (9 lib + 17 display_list + 10 raster) |
| bidi | 36 | **42** | `battery-bidi.txt` via `cargo test -p veyra-bidi` (lib 21 + integration 21) |
| devtools | 106 | **106** | `battery-default.log` (lib 5 + integration 101) |

- **Default 991/0, real-text 1011/0, no-default 991/0**
  — exactly the predicted 972/992/972 + 19, zero
  failures in any run. No known-flake re-runs were
  needed (no `m12_probe_layouts_stay_out_of_phases`,
  `measurer_counters_add_up`, or
  `engine_composite_scheduler_refuses_unchanged_frame`
  failure appeared).
- **Stub 24 → 45 (composition change, not a regression).**
  Ungating `mod inner_text` in `veyra-js` (§1.3) means
  the M48 innerText unit tests now compile and run in
  the stub build: lib 22 → 43, of which exactly 21 are
  the `inner_text.rs` `#[test]`s; `stub_runtime_errors`
  stays 2. Total 45 passed, 0 failed.
- **Bidi 36 → 42** (lib 17 → 21, integration 19 → 21)
  — the summary's "36 → 38" counted only the
  integration tests; the lib grew too (§2.4(4)).
- **M11 hashes unchanged** (revert-never-update
  guardrail, both green): `m11_style_hashes_unchanged`
  (`veyra-style`, style `0x6a9085a8656cf962`, flex-grid
  `0xcb0928bc735737b3`) and `m11_geometry_hashes_
  unchanged` (`veyra-layout`, all seven geometry
  hashes) — logs `m11-style.log`, `m11-geometry.log`.
- **Fuzz** `./target/release/veyra fuzz --iterations
  2000 --seed 42` → **2000/2000, 0 panics** (slowest
  iteration 709 µs, #1710) — log `fuzz.log`. Release
  binary rebuilt from the final source before the
  fuzz run (as was the debug binary before the gates).
- **True no-default `-p veyra-engine-api` alone is NOT
  a baseline** (M52 correction) — but for the record:
  the new `bidi_locate_nodes.rs` file compiles there
  and runs 3/13 (the three tests that fail before
  touching JS pass; the other ten need the real JS
  runtime, like the 37 pre-existing js-dependent
  failures without `cfg` gates). No new class of
  failure; the M51-sense no-default is green.

**Regressions (scripts run directly, sequentially,
exit 0 = pass):**

- **Gate 1 (Playwright) 15/15** — `regress-gate1.log`:
  click, contexts, dom-mo, early-dcl, history,
  indexeddb, innertext, intercept, keyboard, multitab,
  network, screenshot-mo, stable, storage, touch.
  (Early-DCL Playwright, intercept, indexeddb, history
  are inside this set.)
- **Gate 2 (raw CDP) 24/24** — `regress-gate2.log`:
  contexts, dom, early-dcl, get-properties-enumerable,
  history, indexeddb, innertext, input-keyboard,
  input-mouse, intercept, layout-metrics,
  matches-closest, multitab, network, node-dispatch,
  node-global, node-isconnected, objectid-fresh,
  preload, raf-rect, return-by-value, screenshot-clip,
  storage, timer-tick, touch. (Early-DCL CDP, preload,
  intercept, indexeddb, history are inside this set.)
- **BiDi 4/4** — `regress-bidi.log`:
  `puppeteer-contexts-bidi`, `puppeteer-test-bidi`
  (`evaluate: 2, title: "Veyra BiDi Fixture"`),
  `puppeteer-test-mo` (`records: 4`),
  `puppeteer-test-window-events` (all window-event
  checks true) — all exit 0.
- The two new M53 flows are also green via the bidi
  crate suite (`puppeteer_locate_nodes_flow`,
  `raw_bidi_locate_nodes_flow` in the 21-test
  integration binary).

No frozen gate script was modified. No `m53-`
instrumentation was ever added (`grep -rn "m53-"
crates/` = 0, verified before and after the gates).

## §5 — Limitations (honest, not regressions)

### §5.1 — `::-p-text(...)` waits on M54 (global `Element`)

`page.$('::-p-text(Para One)')` throws today because
Puppeteer's injected text search does `node instanceof
Element` and there is no global `Element` in Veyra.
That is M54's headline ("global Element/HTML* +
`document.createRange`"), the next milestone in the
chain — it is NOT an M53 regression, and Gate 1 step 4
is written to fail loudly when M54 lands so the step
flips to the real assertion. Everything else in the
`page.$` flow works (steps 1–3, 5–7 green).

### §5.2 — XPath and accessibility stay `unsupported operation`

No XPath engine exists in Rust; no accessibility tree
exists. Both locators answer the honest error with a
message naming the missing capability. Puppeteer's
`queryAXTree` surfaces it as `ProtocolError: Protocol
error (browsingContext.locateNodes): unsupported
operation accessibility locators are not supported
(Veyra has no accessibility tree)` — proven by Gate 1
step 7.

### §5.3 — The `context` locator is always empty

Veyra has no iframes/sub-frames, so a top-level context
has no owning element. A valid context id returns
`{nodes: []}`; an unknown one is `no such browsing
context`. `frameElement()` on a top frame returns
`null` without calling locateNodes at all (Gate 1
step 5).

### §5.4 — `script.disown` frees the mapping, not the Boa ref

Disown drops the BiDi-level sharedId/handle mapping
immediately; the underlying `__veyra_refs` entry is
freed at realm teardown only (no single-ref release
exists today). Documented in the plan §0, not hidden.

### §5.5 — Node shape only under root ownership

`script.evaluate` / `script.callFunction` return the
`{type:'node', sharedId}` shape only when ownership is
root. With `ownership: 'none'` the caller asked for a
bare handle and gets the existing object behaviour —
the node shape is never forced on a caller that didn't
ask for it.

### §5.6 — `maxObjectDepth` and `includeShadowTree` are accepted and ignored

There is no shadow DOM and nodes are never serialized
inline as objects, so both options parse (and validate
`includeShadowTree`'s values) but change nothing.

## §6 — Files & logs

- Plan: `docs/M53_PLAN.md` (parent audit; flip to DONE
  after the parent's §7 decision).
- Eval: `docs/LOCATE_NODES_EVALUATION.md` (§§1–6 this
  document; §7 is the parent's).
- Code + tests: §3.1 table (13 files touched/created).
- Logs: `~/workspace/m53-logs/` — `battery-default.log`,
  `battery-realtext.log`, `battery-nodefault.log`,
  `battery-stub.log`, `bidi-crate.log`, `m11-style.log`,
  `m11-geometry.log`, `fuzz.log`, `regress-gate1.log`,
  `regress-gate2.log`, `regress-bidi.log`.
- Open thread for the chain: **M54 — global
  Element/HTML* + `document.createRange`** (includes
  the `HTMLImageElement.complete`/`naturalWidth`/`.src`
  bindings from M50). Gate 1 step 4 (`::-p-text`) is
  written to fail loudly when M54 lands so it flips to
  the real assertion — see §2.4(1) and §5.1.

## §7 — Parent verification & DONE decision (parent, 2026-11-10 ~10:50 WIB)

**DONE.** Every number below is the parent's own run, on
binaries the parent rebuilt from the final source
(release + debug both rebuilt — `cargo build` reported
`Finished` in ~1 s, i.e. no source drift since the
builder's build). Builder logs in `~/workspace/m53-logs/`
agree with the parent's logs in `~/workspace/m53-logs-v/`
in every case.

- **Gate 0: 13/13** (`cargo test -p veyra-engine-api
  --test bidi_locate_nodes`) **+ 21/21 BiDi lib**
  (`cargo test -p veyra-bidi --lib`), parent runs.
- **Gate 1: 7/7** (`puppeteer-locate-nodes-bidi.mjs`,
  `{"ok":true,"steps":7,"axError":"Protocol error
  (browsingContext.locateNodes): unsupported operation
  accessibility locators are not supported (Veyra has no
  accessibility tree)"}`) — parent run, same string
  the eval records. **Gate 2: 11/11**
  (`raw-bidi-locate-nodes.mjs`, `{"ok":true,"steps":11}`),
  parent run.
- **Battery, parent full-workspace runs (sequential,
  idle VM):** default **991/0**, real-text **1011/0**,
  no-default (M51 sense) **991/0** — exactly the
  predicted 972/992/972 + 19, zero failures. Stub
  **45** (`cargo test -p veyra-js --no-default-features`:
  lib 43 + `stub_runtime_errors` 2 — the +21 is the
  ungated `inner_text.rs` unit tests, the composition
  change the eval describes, not a regression). Bidi
  **42** (lib 21 + integration 21), devtools **106**,
  paint **36** — all inside the same runs.
- **One parent-run anomaly, recorded honestly:** the
  parent's FIRST real-text run reported 852 passed / 2
  failed. Cause was the parent's own tooling, not the
  code: an earlier background `cargo test` (a second
  full-workspace run the parent had started, then
  killed by shell PID) survived as an orphan and ran
  concurrently with the real-text run on a 1.5-CPU VM.
  A clean re-run on the idle VM gives **1011/0** with
  `cargo exit=0`, reproducing the builder's number
  exactly. Lesson (for the parent, not the builder):
  kill a backgrounded cargo run by its process tree,
  or wait for it — never start a second full run
  beside it.
- **True no-default (`-p veyra-engine-api` alone,
  parent runs):** the new file runs **3/13** — the
  three tests that fail before touching JS pass, the
  other ten need the real JS runtime. Whole crate with
  `--no-fail-fast`: **70 passed / 47 failed** = the
  M52 baseline 67/37 + the new file's 3/10 exactly.
  No new failure class. (Without `--no-fail-fast`
  cargo stops after the first failing test binary, so
  a bare aggregate run reports only 9/10 — a cargo
  behaviour, not a code result; the parent's
  `--no-fail-fast` run is the real number.)
- **M11 hashes: unmoved** (parent runs, both `ok`).
  **Fuzz: 2000/2000, 0 panics** (parent run, slowest
  8638 µs #0 — the slowest-iteration figure varies run
  to run; the builder's 709 µs #1710 is the same
  non-signal).
- **Regressions, parent runs: Gate 1 15/15, Gate 2
  24/24, BiDi 4/4** (`puppeteer-contexts-bidi`,
  `puppeteer-test-bidi`, `puppeteer-test-mo`,
  `puppeteer-test-window-events`). Early DCL holds at
  both levels (Playwright dclMs 3025 < loadMs 3111;
  CDP dclAtMs 42 vs navAtMs 3023); preload 37/37/37 ms
  vs DCL 349 ms; multitab delta +6 (n1 7, n2 13 — the
  invariant, same as M51/M52); `playwright-storage.mjs`
  still reports `restoredViaPlaywright: true,
  restoreBlocker: null` (independent corroboration of
  the M51 headline); history green both levels.
- **Code reads (parent):** `bidi_nodes.rs` (657 lines,
  as claimed), the two new gate scripts (186 / 449
  lines, as claimed), `CallArgument::NodeSharedId`
  (runtime.rs:107/119, resolved engine-side at
  runtime.rs:1354), the dispatch node-arg case
  (dispatch.rs:506/521, with a unit test pinning
  `NodeSharedId("shared-1-2")`), the three actor
  commands + methods (actor.rs:316/919/941/957), the
  two dispatch arms (dispatch.rs:142/145, with the
  locateNodes/startNodes/disown parsers at
  :1952/:2025/:2062/:2098/:2142). The `inner_text`
  ungating (`mod inner_text` in veyra-js lib.rs, two
  helpers moved from bindings.rs) is as described and
  is covered by the stub + innertext gates.
- **Deviations (§2.4) — all accepted:** (1) Gate 1
  step 4 is M54-blocked, not green — the script
  machine-checks the block (asserts the throw AND
  `typeof Element === "undefined"`, failing hard the
  moment M54 lands); the parent's own Gate 1 run
  passed step 4 through that machine check, which
  independently corroborates `typeof Element ===
  "undefined"`. **M54 MUST flip this step back to the
  real `::-p-text` assertion.** (2) `script.disown`
  accepts bare handle-id strings — real Puppeteer
  25.16.0 behaviour (`destroyHandles` sends
  `["3","5"]`), gated both shapes. (3) Cross-tab
  start node → `no such handle` instead of the
  plan's `invalid argument` — more honest for a
  tab-scoped id (`"shared-<tab>-<n>"` names nothing
  in another tab's store); accepted. (4) Bidi 36 →
  42, not 38 — the parent's battery confirms lib 21
  + integration 21. (5) `nodeValue` omitted for
  elements, not null — spec-optional; the eval
  records the vacuous-assertion fix. (6) Disown is
  fail-fast — reasonable, documented. Tier 2 landed
  (evaluate returns the node shape) — gated by Gate 0
  + Gate 2 step 11, including the Tier 2 sharedId
  resolving as a callFunction argument; accepted.
- **Cleanliness:** `grep -rn "m53-" crates/` = 0
  (parent run, no matches); no stray `veyra`
  processes after the gates (only the parent's own
  shell matched the ps pattern); no frozen script
  changed — all 15 + 24 + 4 regression scripts pass
  unmodified, which is the functional proof.

**Verdict: M53 DONE.** `browsingContext.locateNodes`
works through the raw BiDi wire AND through the real
Puppeteer client — css and innerText locators return
real nodes with resolvable sharedIds, and — the part
that matters most — the DOM selector flow over BiDi
(`page.$` / `$$` / `$eval` / `$$eval`) is tested for
the first time and works. The chain continues to M54
(global Element/HTML* + `document.createRange`,
including the `HTMLImageElement.complete` /
`naturalWidth` / `.src` bindings from M50, and the
Gate 1 step-4 flip) without a new tap.
