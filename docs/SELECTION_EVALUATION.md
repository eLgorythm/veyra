# M58 — Global `Document` + `getSelection` + `createTreeWalker` + `DOMRect`: Evaluation

Milestone M58 (plan: `docs/M58_PLAN.md`), third step of the M56–M59 chain
El authorized on 2026-11-10 ("oke selesaikan semua"). Unlocks Playwright
`locator.selectText()` and the `page.screenshot({ caret: 'hide' })` path
(`collectRoots` walks a `TreeWalker`).

## 1. What was built

Three new modules in `crates/veyra-js/src/`, all `#[cfg(feature = "js")]`:

- **`domrect.rs`** — `DomRectState` (`Cell<f64>` x/y/width/height +
  `readonly`) wrapped in `DomRectData { state: Rc<DomRectState> }`
  (the `RangeData` pattern — a borrowed reference into a JS object
  cannot escape a native call; the first draft returned `&DomRectData`
  and failed E0515). `DOMRect` and `DOMRectReadOnly` are both
  constructible (`new DOMRect(x, y, width, height)`, all args default
  0; missing/`undefined` → 0, NaN → 0, else `to_number`, strings
  coerce); accessors `x`/`y`/`width`/`height`/`top`/`right`/`bottom`/
  `left` (top=y, left=x, right=x+width, bottom=y+height); `toJSON()`
  returns the plain `{x, y, width, height, top, right, bottom, left}`;
  chain `DOMRect` → `DOMRectReadOnly` → `Object.prototype`;
  `DOMRect`'s x/y/width/height settable, `DOMRectReadOnly`'s read-only.
  Plain call throws `TypeError("<name> constructor requires 'new'")`.
  **Tier 2 `DOMRect.fromRect(rect)` landed** (missing/non-numeric
  fields read as 0).
- **`selection.rs`** — `Selection` is NOT constructible; one singleton
  per window/document, stored in `HostState` (see §5) and returned by
  both `window.getSelection()` and `document.getSelection()`.
  Members: `rangeCount`, `getRangeAt(i)` (only index 0; anything else
  or an empty selection throws named
  `TypeError("IndexSizeError: getRangeAt() index out of range")`),
  `addRange(range)` (**COPIES the range's boundaries** — a fresh
  `RangeState` clone, never aliases the caller's Range object),
  `removeAllRanges()`, `collapse(node, offset)` (clamped via
  `clamp_offset`), `toString()` via reused `range_text` (whitespace
  NOT collapsed — documented approximation, unlike Chrome which uses
  rendered text), `anchorNode`/`anchorOffset`/`focusNode`/
  `focusOffset`/`isCollapsed` (empty: all `null`/0/`true`).
  **Tier 2 `Selection.selectAllChildren(node)` landed.**
- **`treewalker.rs`** — `TreeWalkerState` (`root`, `whatToShow`,
  `filter_ref: Option<u64>`, `current: RefCell<NodeRef>`) wrapped in
  `TreeWalkerData { state: Rc<TreeWalkerState> }`.
  `document.createTreeWalker(root, whatToShow, filter?)` + `NodeFilter`
  global (plain namespace object, 16 constants: `SHOW_ALL`
  0xFFFFFFFF, `SHOW_ELEMENT` 0x1, `SHOW_ATTRIBUTE` 0x2, `SHOW_TEXT`
  0x4, `SHOW_CDATA_SECTION` 0x8, `SHOW_ENTITY_REFERENCE` 0x10,
  `SHOW_ENTITY` 0x20, `SHOW_PROCESSING_INSTRUCTION` 0x40,
  `SHOW_COMMENT` 0x80, `SHOW_DOCUMENT` 0x100, `SHOW_DOCUMENT_TYPE`
  0x200, `SHOW_DOCUMENT_FRAGMENT` 0x400, `SHOW_NOTATION` 0x800,
  `FILTER_ACCEPT` 1, `FILTER_REJECT` 2, `FILTER_SKIP` 3).
  `TreeWalker`: `root`, `whatToShow`, `filter`, `currentNode`
  (get/set), `parentNode()`, `firstChild()`, `lastChild()`,
  `previousSibling()`, `nextSibling()`, `previousNode()`,
  `nextNode()`. Traversal walks the veyra-dom tree; `whatToShow`
  is a bitmask (defaults to `SHOW_ALL` when omitted/`undefined`);
  optional `filter` — a JS function OR an object with `acceptNode`
  — honoured (ACCEPT/SKIP/REJECT; anything else → `FILTER_SKIP`);
  a filter that throws propagates (re-raised as TypeError carrying
  the original message); filter stored by ref id under
  `__cb_<id>` (the `call_stored_callback` pattern — `HostState`
  forbids storing callback `JsValue`s directly); `root` must be a
  Node (throw otherwise). No shadow DOM.

Wiring (`bindings.rs`, `lib.rs`, `runtime.rs`, `range.rs`):

- Global `Document` via `build_abstract_constructor` ("Illegal
  constructor"); `Document.prototype` IS the document proto built by
  `build_document_proto` (rewired, not a second proto); chain
  `Document` → `Node` → `EventTarget`; `document instanceof
  Document`, `document.constructor === Document`,
  `Document.prototype.constructor === Document`.
- Globals installed: `Document`, `DOMRect`, `DOMRectReadOnly`,
  `NodeFilter`, `Selection`, plus global `window.getSelection`;
  document proto gains `createTreeWalker` + `getSelection`.
- Element `getBoundingClientRect` / `getClientRects` and Range
  `getBoundingClientRect` / `getClientRects` now return real
  `DOMRect` instances via `new_dom_rect` — hook logic and numbers
  unchanged, only the wrapper. `rect_object`'s only remaining caller
  is `DOMRect.toJSON()`.
- Element `isContentEditable` accessor: `contenteditable`
  `"true"`/`""` → `true`, `"false"` → `false`, absent/`"inherit"`/
  other → walk up element ancestors; document → `false`.
- `Range.selectNode` / `selectNodeContents` gained the DocumentType
  guard (named TypeError). The "different document" check is vacuous
  (one document per tab) — recorded, not implemented.
- `RangeState` gained a `Clone` derive; `node_length` /
  `clamp_offset` / `range_text` made `pub(crate)`; new
  `range_with_state` (used by refactored `new_range` and
  `cloneRange`, removing duplicated proto lookup).
- **`serialize_object_value` (`runtime.rs`) gained a DOMRect
  branch** (see §5, deviation j): a `DOMRect` instance now
  serializes by value as its `toJSON()` shape, for CDP
  `Runtime.evaluate` with `returnByValue` and BiDi
  `script.evaluate` (both share `BoaRuntime::serialize_object`).
  This was found by the regression run, not the plan (§4).

Step 0 probe (against the pre-M58 build,
`~/workspace/m58-logs/step0-probe.log`): all 10 typeofs
`"undefined"` — `Document`, `DOMRect`, `DOMRectReadOnly`,
`NodeFilter`, `Selection`, `TreeWalker`, `window.getSelection`,
`document.getSelection`, `document.createTreeWalker`,
`document.body.isContentEditable`. Gap confirmed exactly as planned.

## 2. Design notes

- Followed the M54 global pattern: `build_abstract_constructor`
  for `Document`; constructible shape for `DOMRect`/`DOMRectReadOnly`
  modelled on how `Range`'s ctor is built (`bindings.rs:6133`,
  `this_is_constructed` check, `"<name> constructor requires 'new'"`).
- `NodeFilter` is a plain namespace object (constants only), picked
  over the `Node`-constants pattern — no constructor exists in
  Chrome, so there is nothing to construct.
- Selection state: one `Option<RangeState>` in `HostState` (see §5c
  for why it is plain, not `Rc<RefCell<…>>`); `addRange` copies in,
  `getRangeAt` copies out — no aliasing in either direction.
- `toString()` reuses the existing `range_text` walker from
  `range.rs` — no third text walker was written.
- TreeWalker traversal is the spec's iterative `traverseChildren` /
  `traverseSiblings` loop, not a recursive walk (see §5b for why
  the first draft was rewritten before Gate 0).
- Spec asymmetry recorded: a previous sibling that is ACCEPT is
  returned directly by `previousNode`, NOT descended into —
  `previousNode` is not the exact inverse of `nextNode`.
- `rect_object` stays alive for `DOMRect.toJSON()`; its key order
  was changed to Chrome's (see §5e).
- No layout/geometry code changed; no `HistoryEntry`/history state
  touched; no shadow DOM added. `this_node` made `pub(crate)`
  (used by the new modules).

## 3. Gates

All logs under `~/workspace/m58-logs/`.

**Gate 0** — `crates/veyra-engine-api/tests/selection.rs`,
**26/26** (`gate0c.log`; first run 22/25, the 3 failures were two
wrong test expectations and one real fix — see §5). Covers:
Document shape + ctor throws; DOMRect defaults/derived/setters/
instanceof chain/plain-call throws/readonly/toJSON/fromRect; rect
methods return DOMRect (styled div 100×50, element + range,
`getClientRects`); Selection singleton + empty state +
`getRangeAt(0)` throws; addRange round-trip + copy semantics +
fresh `getRangeAt` objects; collapse/removeAllRanges/
selectAllChildren; NodeFilter all 16 constants; TreeWalker
SHOW_ELEMENT order `["root","x","y","z"]`, SHOW_TEXT
`["deep","last"]`, SHOW_ALL default order, comment node, REJECT
vs SKIP (`["z"]` vs `["y","z"]`), function-form filter,
currentNode get/set + parentNode/firstChild/lastChild/
nextSibling/previousSibling round-trip, nextNode-from-leaf
(`deep|z`), previousNode parent fallback (`y|x`, `z|x`),
firstChild-stays-inside; isContentEditable values + inheritance;
selectNode/selectNodeContents DocumentType throws (fixture asserts
`document.firstChild.nodeType === 10`); **DOMRect serializes by
value** (`serialize_object` returns the 8 numbers for a rect and
for a `getClientRects()` array — the §5j fix, pinned).

**Gate 1** — `crates/veyra-devtools/tests/client/playwright-selection.mjs`,
**6/6 steps, 28 assertions** (`gate1b.log`). Document shape;
DOMRect instanceof + 100×50 numbers, values/derived, toJSON Chrome
order, fromRect, readonly; walker order + constants + REJECT/SKIP;
**`page.locator('#p').selectText()` end-to-end** → `toString()`
`"Hello world"`, rangeCount 1, anchorNode is the `<p>` element,
offsets 0/1, window/document same Selection; **`page.screenshot({
caret: 'hide' })` 28,130 bytes PNG** (the `collectRoots` walker
path); isContentEditable true/inherited/false.

**Gate 2** — `crates/veyra-devtools/tests/client/cdp-selection.mjs`,
**6/6 steps** (`gate2b.log`). Same surface via
`Runtime.evaluate` + clipped `Page.captureScreenshot` (3,934
bytes PNG, 100×100 clip); JS-driven selection round-trip +
removeAllRanges. First run: all assertions passed but the script
hung (>120 s, killed) — the success path never killed the server
child or closed the fixture HTTP server, so Node's event loop
stayed alive. Fixed teardown (`server.kill('SIGTERM');
fixture.close();` after `ws.close()`); re-run exit 0, no orphan
server. Script bug, not an engine bug (§5f).

**Gate 3** — `crates/veyra-bidi/tests/client/puppeteer-selection-bidi.mjs`,
**6/6 steps** (`gate3.log`). Same surface via `script.evaluate` +
JS-driven selection round-trip (Puppeteer has no
`locator.selectText()`) + BiDi screenshot 19,349 bytes PNG.

## 4. Battery + regressions

Regressions (`run-regressions.sh`, 60 scripts: 20 Gate 1 + 30
Gate 2 + 7 BiDi + the 3 extras `playwright-probe`,
`playwright-test`, `playwright-wikipedia`):
**first run 59/60** — `cdp-raf-rect.mjs` failed:
`#target rect is (0,0,200,100), got undefined`. Cause: the CDP
`returnByValue` serializer refuses any object whose prototype is
not `Object.prototype` (`runtime.rs: serialize_object_value`) —
a `DOMRect` instance therefore failed the whole walk. Fixed with
the DOMRect serializer branch (§5j); **second run 60/60, 0
failures** (`regressions2.log`). No frozen script was changed; the
fix is in the engine, and the M35 numbers are asserted unchanged
by the same frozen script.

Battery — fixed driver copied from `~/workspace/m57-logs-v/run-battery.sh`
to `~/workspace/m58-logs/run-battery.sh`, used unchanged
(`battery-progress.txt` + per-step logs). Post-M57 baselines:
default 1036, real-text 1056, no-default 1036, stub 45, paint 38,
bidi 42, devtools 106, true no-default 70/47.

- default **1062/0** (1036 + 26 new Gate 0 tests, exactly)
- real-text **1082/0** (1056 + 26)
- no-default **1062/0** (1036 + 26)
- stub **45/0** (unchanged)
- paint **38** (lib 11 + display_list 17 + raster 10, unchanged)
- bidi **42** (lib 21 + integration 21, unchanged)
- devtools **106** (lib 5 + integration 101, unchanged)
- true no-default **70/47** (exit 101, expected); failure set
  diffed against M56's `battery-true-nodefault.log`: **47/47
  byte-identical**
- M11 hashes: style ✓ (`m11_style_hashes_unchanged`),
  geometry ✓ (`m11_geometry_hashes_unchanged`)
- fuzz **2000/2000, 0 panics** (slowest iteration 15627 µs, #0)
- `grep -rn "m58-" crates/` = **0**

## 5. Deviations from the plan (and why)

a. **Range mutation methods already existed (plan §0 stale).**
   `selectNode`, `selectNodeContents`, `setStart`, `setEnd`,
   `setStartBefore/After`, `setEndBefore/After`, `collapse`,
   `cloneRange` are all implemented in `crates/veyra-js/src/range.rs`
   (with `compare_points` ordering, `clamp_offset`,
   `common_ancestor`, `range_text` for `Range.toString()`). Tier 1
   item 4 therefore needed test verification, not implementation.
   Only the DocumentType guard was added. The plan's out-of-scope
   list names `setStart`/`setEnd`/etc. as "not this milestone" —
   they already exist; no work needed.
b. **TreeWalker traversal rewritten to the spec's iterative loops
   before Gate 0.** The first recursive `traverseChildren` /
   `traverseSiblings` draft did NOT match spec loop semantics:
   `nextNode` from a leaf node returned null (missing the
   `traverseSiblings` fallback), `firstChild` could leak out of
   the subtree through the ascend in `traverseSiblings`, and
   `previousNode` lacked the parent-fallback loop. Rewrote to the
   iterative spec versions: `traverse_children` iterates only the
   node's own children (ACCEPT → return; SKIP → recurse into the
   child; REJECT → next child; never leaves the node);
   `traverse_siblings` walks the sibling chain then ascends to the
   parent and repeats, stopping at the root (the parent itself is
   NOT filtered there); `nextNode` = `traverseChildren` then
   `traverseSiblings`; `previousNode` = the spec loop
   (`traverseSiblings` backwards, then filter the parent chain —
   ACCEPT returns the parent, SKIP/REJECT keep ascending — until
   the root). Pre-gate correction, caught during Gate 0 design.
c. **`HostState.selection` is plain `Option<RangeState>`, not
   `Rc<RefCell<…>>` as the plan sketched.** Nothing else holds a
   reference to the selection state — `addRange` copies in,
   `getRangeAt` copies out — so the indirection was unnecessary.
d. **Plan's Gate 1 step-4 expectation corrected.** The plan said
   "anchorNode is the paragraph's first text node" after
   `selectText()`. Wrong: `selectNodeContents(p)` anchors on the
   ELEMENT — `(p, 0)` → `(p, childCount 1)` — so `anchorNode` is
   `<p>`, `anchorOffset` 0, `focusOffset` 1. Gate 0's first run
   caught the same mistake in the Rust test; all three gates
   assert the correct element-anchor semantics.
e. **`rect_object` key order changed to Chrome's.** It built keys
   as `x, y, width, height, top, left, right, bottom`; Chrome's
   `DOMRect.toJSON()` order is `x, y, width, height, top, right,
   bottom, left`. Reordered (its only remaining caller is
   `toJSON()`; no test depended on the old order). Real fix found
   by Gate 0.
f. **Gate 2 first run hung on missing teardown (script bug).**
   See §3. Fixed in the script; no engine change.
g. **`text_content` returns `""` for comments (pre-existing, not
   changed).** Veyra's `text_content` helper returns `""` for
   `Comment`/`DocumentType` nodes (`node.rs:492`, deliberate). The
   Gate 0 comment test now asserts `nodeType === 8` + `nodeValue
   === 'c'` (`data` is text-only in Veyra, M23).
h. **`this_node` made `pub(crate)`** (used by the new modules).
i. **Both Tier 2 items landed** (`DOMRect.fromRect`,
   `Selection.selectAllChildren`) — each was genuinely one line
   plus its test.
j. **DOMRect serialization by value (regression-found, §4).**
   The CDP/BiDi `returnByValue` serializer
   (`BoaRuntime::serialize_object` → `serialize_object_value`)
   deliberately refuses non-plain objects ("dates, RegExps,
   Maps/Sets, Errors, and Veyra's own DOM wrappers all have other
   prototypes and fail the walk instead of serializing as a
   misleading `{}`"). A `DOMRect` has a well-defined plain
   representation — its `toJSON()` shape — and Chrome serializes
   DOMRect by value the same way, so the serializer now has a
   `DomRectData` branch returning the eight numbers (also covers
   arrays of rects, i.e. `getClientRects()`). The branch is
   inside the `#[cfg(feature = "js")]` `impl BoaRuntime`, so the
   stub build is unaffected (verified: `cargo check -p veyra-js
   --no-default-features` clean). Pinned by a new Gate 0 test
   (`dom_rect_serializes_by_value`, 26th test). The frozen
   `cdp-raf-rect.mjs` was NOT touched — the fix is in the engine.

## 6. Follow-ups (not done, need a pick or a later milestone)

Carried from the plan + found during M58:

- `Selection.extend` / `setBaseAndExtent` /
  `deleteFromDocument` / multi-range selections / direction
  (out of scope, unchanged).
- Remaining Range mutation methods beyond what already exists in
  `range.rs`: `cloneContents` / `extractContents` /
  `deleteContents` / `insertNode` / `surroundContents` /
  `compareBoundaryPoints` / `detach`.
- Real `getClientRects` fragment lists (per-text-node fragments;
  M54 note: Range + partial-range shrinking).
- `Selection.toString()` uses `textContent` semantics — Chrome
  uses rendered text (whitespace collapse across nodes, M48
  deviation); `Range.toString()` has the same approximation.
- `getBoundingClientRect` on a text-node range returns the PARENT
  element's rect (M54 documented approximation — text nodes have
  no geometry entries).
- Contenteditable typing / `beforeinput` / `input` events
  (the focusable check at `bindings.rs:658` reads the
  `contenteditable` attribute directly — any value counts,
  including `"false"` — a pre-existing quirk, not M58's to fix;
  `range.rs:28` notes the typing path is dormant).
- `history.state` identity caching (M57 §7 finding: `history.state
  === history.state` is `false` for object states — Chrome caches
  the deserialized value per document).
- Other DOM wrappers still refuse `returnByValue` serialization
  by design (nodes, dates, etc.) — only `DOMRect` got a branch,
  because it has a canonical plain shape. Whether `DOMPoint` /
  `DOMMatrix` (whenever they land) should get the same treatment
  is a decision for that milestone.
- `NodeFilter` is a plain object; if a later milestone needs
  `instanceof NodeFilter` checks, it must become a real ctor.

## 7. Independent verification (parent)

Parent re-ran everything from the post-M58 tree; builder's
numbers are **confirmed, not trusted**.

- **Builds:** `cargo build --offline` debug + release, both
  exit 0 (`~/workspace/m58-logs-v/build-debug.log`,
  `build-release.log`).
- **Gate 0:** `cargo test -p veyra-engine-api --test selection`
  → **26 passed, 0 failed** (`gate0.log`).
- **Gate 1:** `node playwright-selection.mjs` → `{"ok":true,
  "steps":6}`, 28 OK assertions (`gate1.log`). Confirmed in the
  parent's own run: `selectText()` → `"Hello world"`,
  `rangeCount` 1; `screenshot({ caret: 'hide' })` 28,130 bytes
  PNG.
- **Gate 2:** `node cdp-selection.mjs` → `{"ok":true,
  "steps":6}`, 29 OK assertions (`gate2.log`).
- **Gate 3:** `node puppeteer-selection-bidi.mjs` →
  `{"ok":true, "steps":6}`, 29 OK assertions (`gate3.log`).
- **Regressions:** parent ran `run-regressions.sh` (all 60
  scripts) → **REGRESSIONS: pass=60 fail=0**
  (`regressions.log`). The frozen `cdp-raf-rect.mjs` passes
  unmodified — the DOMRect serializer branch is real, not a
  test edit.
- **Code reads (parent):** `domrect.rs` (329 lines — ctor
  coercion NaN→0, derived edges, `Cell<f64>` shared state),
  `selection.rs` (255 lines — singleton marker, copy-in /
  copy-out, no aliasing), `treewalker.rs` (581 lines —
  `traverse_children` / `traverse_siblings` iterative spec
  loops; `nextNode` children-then-siblings; `previousNode`
  sibling-backwards then parent-chain fallback stopping at the
  root). `serialize_object_value` branch at `runtime.rs:1588`,
  inside the `#[cfg(feature = "js")] impl BoaRuntime` — stub
  build unaffected by construction. Deviation (a) confirmed:
  Range mutation methods are registered via `set_method`
  string names in `range.rs:430–471` — they predate M58.
  `Document` wiring at `bindings.rs:5980–5985` (abstract ctor
  over the existing document proto). No geometry/layout code
  touched; `grep -rn "m58-" crates/` = 0 (builder; parent
  re-grepped: 0).
- **Battery (parent run, fixed driver):** default **1062/0**,
  real-text **1082/0**, no-default **1062/0**, stub **45/0**,
  paint **38**, bidi **42**, devtools **106** (the three crate
  counts re-run directly by the parent: `cargo test -p
  veyra-paint` 38/0, `-p veyra-bidi` 42/0, `-p veyra-devtools`
  106/0), true-no-default **70/47** (exit 101, expected;
  failure set diffed by test name against M56: **identical
  47/47** — the raw-log diff is only line numbers, thread IDs,
  and ordering), M11 style ✓ / geometry ✓, fuzz **2000/2000,
  0 panics** (slowest 10,576 µs). Every number matches the
  builder's exactly.

- **Parent finding — driver path bug (mine, not the
  builder's):** the parent copied `run-battery.sh` from
  `~/workspace/m57-logs-v/` without updating its hardcoded
  `L=~/workspace/m57-logs-v`, so this battery run wrote into
  the M57 log dir and overwrote M57's raw battery logs
  (`battery-default.log`, `battery-realtext.log`, …) and
  appended to M57's `battery-progress.txt` (M58 entries start
  "START default 17:19:33", after M57's "ALL DONE 16:17:21").
  The M57 numbers themselves survive in the M57 eval §7,
  `ENGINE_DECISIONS`, and goal entry — only the raw logs are
  lost. The M58 numbers are valid (same counts the builder
  measured from its own logs in `~/workspace/m58-logs/`);
  the parent copied this run's logs into
  `~/workspace/m58-logs-v/` after it finished. Lesson for
  M59: when copying the fixed driver, update `L=` to the new
  milestone's log dir first — the builder did this correctly
  (`L=~/workspace/m58-logs`); the parent did not.
- **Verdict:** M58 DONE. All four gates green, regressions
  60/60, battery matches the builder on every config, M11
  hashes unmoved, fuzz 2000/2000, true-no-default failure set
  identical to M56. No deviation rejected; deviation (j)
  (DOMRect serializer branch) is the right fix — it matches
  Chrome's by-value serialization and is pinned by a Gate 0
  test.
