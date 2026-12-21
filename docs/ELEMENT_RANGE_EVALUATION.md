# M54 — Global `Element` / `HTML*Element` + `document.createRange()` Evaluation (§§1–6)

## §1 — The gap, and the driver contract (re-verified from source)

### §1.1 — What was blocked

Only ONE node global existed: `Node` (M29). Everything the
Playwright and Puppeteer drivers take for granted was absent:

- `typeof Element === "undefined"` — proven by a raw-BiDi
  probe in M53 (`document.body instanceof Element` threw
  `ReferenceError: Element is not defined`).
- No `HTMLElement`, no `HTML*Element` (so `input instanceof
  HTMLInputElement` was untestable, and Puppeteer's
  `ElementHandle.contentFrame()` — `element instanceof
  HTMLIFrameElement || HTMLFrameElement` — could never be
  true).
- No `document.createRange()` / `Range` — the Playwright
  `text=` / `getByText` engine calls `document.createRange()`,
  `selectNode(node)`, `getBoundingClientRect()`,
  `setStart(document, 0)`, `collapse(true)` in
  `isVisibleTextNode` (driver `coreBundle.js` 1.65.0).
- `HTMLImageElement.complete` / `naturalWidth` / `naturalHeight`
  / `.src` unbound (M50 gap) — `page.$('img')` handles could
  not report load state.
- The M38 §3 deviation was still open: `value` / `type` /
  `defaultValue` / `selectionStart` / `selectionEnd` /
  `select()` lived on the SHARED `__element_proto`, so
  `div.value = x` was swallowed instead of creating an own
  JS property (Chrome behaviour).

### §1.2 — The driver contract, re-read from the driver sources

Playwright-core 1.65.0 (`coreBundle.js`, re-read for this
milestone — the plan's §2 audit is confirmed, plus two
finds the audit missed, §2.4):

- `instanceof Element` 8×, `HTMLFormElement` 1×,
  `HTMLInputElement` 4×, `HTMLTextAreaElement` 2×,
  `HTMLElement` 1× (contenteditable path), `instanceof Node`
  1× (selectOption). `HTMLDivElement` / `Span` / `Anchor` /
  `Button` / `UnknownElement` / `Document` 0×.
- `createRange` 3×: (1) `isVisibleTextNode` — the `text=...`
  / `getByText` path; (2–3) contenteditable focus/typing —
  DORMANT (`isContentEditable` is not built).
- `getClientRects` 4×. `createTreeWalker` / `NodeFilter` ONLY
  in `inPagePrepareForScreenshots` → `collectRoots`, called
  only when screenshot options are set — plain
  `page.screenshot()` early-returns before it (why M26 is
  green); screenshots WITH those options still throw — named
  follow-up, NOT Tier 1.
- `shadowRoot` 57×, always guarded `node instanceof Element ?
  node.shadowRoot : null` (`undefined` worked before this
  milestone; `null` is correct — now returned).
- **`Node.contains` (audit miss #1):**
  `shouldSkipForTextMatching` calls
  `document.head.contains(element)` for EVERY element the
  `text=` engine visits. `Node.prototype.contains` did not
  exist — `page.$('text=...')` threw `TypeError: not a
  callable function` at the first element. Found by Gate 1,
  fixed in the build (§2.4).
- **`ShadowRoot` (audit miss #2):** Puppeteer 25.16's PQuery
  `domSort` runs `node instanceof ShadowRoot` (in
  `DepthCalculator.calculate`) for every `::-p-text` result.
  No `ShadowRoot` global existed — `ReferenceError:
  ShadowRoot is not defined` aborted the query, surfacing as
  an "Uncaught" page exception with an EMPTY message (the
  exception's message does not survive Puppeteer's BiDi
  error path). Found by Gate 3, fixed in the build (§2.4).
  CSS selectors (`page.$('#x')`) bypass PQuery entirely —
  they go through BiDi `locateNodes` — which is why M53's
  `page.$('#x')` worked while `::-p-text` threw.

Puppeteer-core 25.16.0 (`TextQuerySelector.js`,
`TextContent.js`, `PQuerySelector.js`, re-read):

- `textQuerySelectorAll` is a GENERATOR over
  `root.childNodes` (`node instanceof Element`,
  `isSuitableNodeForTextMatching` = not SCRIPT/STYLE and not
  inside `document.head`, `createTextContent` = recursive
  text walk + a `MutationObserver` that erases cache entries
  on mutation). `createTextContent` calls
  `getTextChangeObserver().observe(root, {childList: true,
  characterData: true, subtree: true})` for every root it
  visits.
- `pQuerySelectorAll` wraps everything in `domSort` (the
  `ShadowRoot` site above) and `PQueryEngine` (async
  generators + `for await`).
- The `text=` engine has NO visibility filter
  (`elementMatchesText` checks text only). A `display:none`
  node's text IS matched — visibility lives in
  `isElementVisible`, used by `isVisible()` / actions, not
  by the query. The gate's first draft asserted the opposite
  and was corrected (§3.3).

### §1.3 — Pre-existing findings the build had to absorb

- The shared-proto problem (M38 §3): the input value model
  lived on `__element_proto`. Moving it is Tier 1 §1.2 of
  the plan; `setSelectionRange` moved with it (§2.4).
- `ImageCache.intrinsic_size(ctx, url)` exists
  (`veyra-resource/src/cache.rs:73`) — `Some((w, h))` only
  on decode success. `Engine::load_images` fetches + decodes
  `<img src>` at document load (batch 2, concurrent). No
  per-URL "attempted and failed" record existed — the
  image-state map is new in M54.
- `img.src` set after load does NOT trigger a fetch
  (single-threaded engine, synchronous evaluate) — the
  setter updates the attribute only; reactive img fetch is a
  named follow-up.
- Text nodes have NO geometry entries —
  `refresh_geometry_map` / `collect_geometry` key fragments
  by the PARENT ELEMENT's pointer. The plan's decision
  stands: a text-node range returns the PARENT ELEMENT's
  rect (documented approximation); partial ranges do NOT
  shrink the rect. Gates assert behaviour (visible →
  non-empty, hidden → empty), NOT exact rect equality for
  text.
- `ResourceLoader::fetch`: 4xx/5xx → `Err(ResourceError)`
  with `HttpStatus(404)`; `data:` images decode inline via
  `fetch_data`. `cache_loaded_image` returns Err on decode
  failure.
- `setup_js_for` runs BEFORE `load_subresources` — so the
  image hook closure (capturing a shared `Rc`) is installed
  before `load_images` populates the map. A fresh `TabJs`
  is built per load (phase-2 literal ~lib.rs:1060;
  `new_empty()` ~lib.rs:210) — the new field went into
  BOTH.
- **The `cdp-preload.mjs:57` 1×1 PNG fixture is CORRUPT**
  (plan correction, §2.4): its zlib stream fails the
  Adler-32 check (`incorrect data check`) and its IDAT CRC
  is wrong (stored `efa2a75b`, calculated `abdf76ae`) —
  confirmed with Python zlib + PIL ("broken data stream").
  The preload gate never noticed because it measures fetch
  timing, not decode. The M54 gates use the VALID RGBA 1×1
  from the loader test (`loader.rs:1410`) instead.

## §2 — Design (what was built, and the load-bearing choices)

### §2.1 — Shape

```
crates/veyra-js/src/
  bindings.rs   — ctors, protos, prototype_for, input move,
                  img members, getClientRects, shadowRoot,
                  createRange, install_globals wiring,
                  Node.contains, ShadowRoot global
  range.rs      — NEW: RangeState/RangeData, boundary
                  arithmetic, rect + text algorithms,
                  build_range_proto / build_range_constructor
  runtime.rs    — ImageState / ImageHook / HostState.image_hook
                  / BoaRuntime::set_image_hook
  lib.rs        — mod range; (js-gated), ImageHook/ImageState
                  re-exports
crates/veyra-engine-api/src/lib.rs
                — TabJs.image_states (+ new_empty + phase-2
                  literal), setup_js_for image-hook install,
                  load_images records Loaded/Failed
crates/veyra-devtools/tests/client/
  playwright-element.mjs   — NEW Gate 1
  cdp-element.mjs          — NEW Gate 2
crates/veyra-bidi/tests/client/
  puppeteer-locate-nodes-bidi.mjs — Gate 3: step-4 flip ONLY
crates/veyra-js/tests/element_global.rs      — NEW Gate 0 (12)
crates/veyra-engine-api/tests/element_range.rs — NEW Gate 0 (4)
crates/veyra-engine-api/tests/server.rs     — /page-img.html route
```

### §2.2 — Choice 1: one table drives ctors, protos, and `prototype_for`

`HTML_ELEMENT_TABLE: &[(&str, &[&str])]` — (constructor name,
tags) — is the single decision point. `ctor_for_tag(tag)` maps
a lowercase tag to its constructor (`HTMLUnknownElement` for
anything unlisted); `proto_key_for_ctor(ctor)` maps a
constructor to its `__veyra_refs` key. `prototype_for` does
ONE borrow of the node (kind + tag) and looks up
`__<ctor>_proto`. `build_html_tag_proto` chains
tag proto → `HTMLElement.prototype` → `Element.prototype` →
`Node.prototype`, and installs the input model on
`input`/`textarea` protos, the image members on the `img`
proto, nothing on the rest. Chrome mappings kept:
`h1`–`h6` → `HTMLHeadingElement`;
`thead`/`tbody`/`tfoot` → `HTMLTableSectionElement`;
`td`/`th` → `HTMLTableCellElement`.

Every constructor is built by one generic helper,
`build_abstract_constructor` (the M29 `Node` shape refactored
onto it, keeping the 12 numeric constants on `Node`):
`new X()` AND plain `X()` both throw `TypeError("Illegal
constructor")`; `X.prototype` IS the proto object itself
(not a copy); `X.prototype.constructor === X` is set on that
same object. `Range` is the one constructible global of the
set (`new Range()` legal at the document root; plain `Range()`
throws TypeError via `this_is_constructed`).

### §2.3 — Choice 2: the image-state hook mirrors the layout hook

`HostState.image_hook: Option<ImageHook>` where
`ImageHook = Rc<dyn Fn(&str) -> Option<ImageState>>` and
`ImageState = Loaded(u32, u32) | Failed` — the same shape as
the M35 layout hook (`Rc` closure over a shared map). The
engine owns the map (`TabJs.image_states:
Rc<RefCell<HashMap<String, ImageState>>>`, reset per document
load); `setup_js_for` installs the hook cloning the map's
`Rc`; `load_images` records BOTH outcomes per batch-2 URL:
`Ok` + decode-ok → `Loaded` with the intrinsic size from the
image cache; `Ok` + decode-err → `Failed`; fetch `Err` →
`Failed`. A URL that never appears (no `<img>` carried it,
or the `src` was set after load) stays absent — `complete`
reads `false` for it. Cache hits still flow through the `Ok`
arm (`fetch_many` serves them), so a re-navigation records
`Loaded` again.

Binding semantics (`install_image_members`, on the `img`
proto only):

- `src`: reflects the attribute, resolved to an absolute URL
  against the document URL (same resolver as `new URL` /
  `resolve_url_input`); no `src` → `""`; unresolvable → the
  raw attribute, never a throw from a getter. The setter
  updates the attribute only (no reactive fetch).
- `complete`: `true` when there is no/empty `src` (never
  fetched), or when the resolved URL is in the map as
  `Loaded` OR `Failed`; `false` when never attempted (incl.
  `src` set after load). No hook (bare runtime) → `false`
  when a `src` is present.
- `naturalWidth` / `naturalHeight`: the intrinsic size when
  `Loaded`, else 0. Empty `src=""` never fetches in Chrome
  (`complete=true`) while the getter returns the resolved
  document URL.

### §2.4 — Choice 3: Range is a native-Rust state object, rects are the documented approximation

`range.rs` (26 KB): `RangeState` / `RangeData` in the
`Rc<RefCell>` pattern of `EventState`. Boundary points are
`(NodeRef, offset)`; offsets clamp to node length (NaN → 0,
negatives saturate — the M38 convention). Setting a boundary
past the other one pulls the other along (the range collapses
to the new point — spec). `compare_points` is a lexicographic
path compare (ancestor sorts first, then offset).
`common_ancestor` is an ancestor-list walk with the
spec's leaf rule: when both boundaries sit in the SAME
character-data node (text/comment), the container is that
node's PARENT — a leaf cannot contain a boundary point
(real bug found by Gate 0, §3.2). `range_text` walks in
document order from the common ancestor, slicing boundary
text by char offset and boundary elements by child index.
`range_rect`: collapsed → zeros; same container → its rect;
different containers → union. `container_rect`: text node →
parent element's rect; no hook → `TypeError` (never fake
zeros). `getClientRects` returns an ARRAY of plain rect
objects (no `DOMRect`).

`Element.getClientRects()` returns `[hook rect]` or `[]`
(no box); no hook → `TypeError`. `Element.shadowRoot` →
`null`. `document.createRange()` returns a fresh range at
the document root; `setStart(document, 0)` does not throw.

### §2.5 — Deviations and extensions vs the plan (all honest, none silent)

1. **`setSelectionRange` moved with the input model.**
   Plan §1.2 lists six members; `setSelectionRange` is
   unambiguously in the same family (it shares the
   selection-state helpers). Extension, not a deviation.
2. **`Node.contains(other)` added (Gate 1 forced it).**
   Not in the plan's audit — the Playwright text engine
   calls `document.head.contains(element)` for every
   element. On `node_proto`, next to `isConnected`. `true`
   for self-or-descendant; missing/`null`/`undefined` →
   `false`; present non-node → `TypeError`.
3. **Global `ShadowRoot` added (Gate 3 forced it).**
   Not in the plan's audit — Puppeteer's PQuery `domSort`
   runs `node instanceof ShadowRoot` for every `::-p-text`
   result. Abstract constructor (`Illegal constructor`
   both ways), plain-object prototype. No shadow DOM exists,
   so nothing is ever an instance — the global exists so
   the check evaluates to `false` instead of throwing.
4. **1×1 PNG fixture corrected (§1.3).** The plan's
   `cdp-preload.mjs:57` pattern is a corrupt PNG; the
   gates use the valid RGBA 1×1 from the loader test
   (`loader.rs:1410`). The preload fixture itself is
   untouched (out of scope — its gate measures fetch
   timing only).
5. **`common_ancestor` leaf rule fixed (Gate 0 found it).**
   Same text node as both boundaries returned the text
   node itself; the spec wants the parent. Fixed in
   `range.rs`, not a plan change (the plan never specified
   the leaf case).
6. **No other scope change.** Tier 2 did NOT land
   (`Document` global, Range mutation methods,
   `window.getSelection` / `Selection`,
   `createTreeWalker` + `NodeFilter`,
   `HTMLInputElement.checked` / select value/options —
   all still follow-ups). Nothing in the out-of-scope list
   was touched: no `DOMRect`, no `isContentEditable`, no
   contenteditable typing, no `check()` / `uncheck()` /
   `selectOption()` / `setInputFiles()`, no shadow DOM, no
   sub-frames, no reactive img fetch, no XPath, no
   accessibility tree, no `checkVisibility` changes, no
   layout/style changes (M11 hashes must not move — §4).

## §3 — Implementation

### §3.1 — Files changed

| File | Change |
|---|---|
| `crates/veyra-js/src/range.rs` | NEW (26,270 bytes): Range state, boundary arithmetic, rect + text algorithms, proto + ctor |
| `crates/veyra-js/src/runtime.rs` | `ImageState` / `ImageHook` / `HostState.image_hook` / `BoaRuntime::set_image_hook` (+ lib.rs re-exports) |
| `crates/veyra-js/src/bindings.rs` | `HTML_ELEMENT_TABLE`, `ctor_for_tag`, `proto_key_for_ctor`, `build_html_element_proto`, `build_html_tag_proto`, `install_input_members` (moved verbatim from `element_proto`), `install_image_members`, `img_src_url`, `rect_object` (moved to module level, shared), `prototype_for` rewrite, `build_abstract_constructor` + `build_node_constructor` refactor, `createRange`, `getClientRects`, `shadowRoot`, `Node.contains`, `ShadowRoot` global, install_globals wiring, module-docs header |
| `crates/veyra-js/src/lib.rs` | `mod range;` (js-gated) |
| `crates/veyra-engine-api/src/lib.rs` | `TabJs.image_states` (+ `new_empty` + phase-2 literal), image-hook install in `setup_js_for`, `load_images` records `Loaded`/`Failed` |
| `crates/veyra-js/tests/element_global.rs` | NEW Gate 0: 12 tests |
| `crates/veyra-engine-api/tests/element_range.rs` | NEW Gate 0: 4 tests |
| `crates/veyra-engine-api/tests/server.rs` | `/page-img.html` route (good 100×100 / 404 / no-src / late-src imgs) |
| `crates/veyra-devtools/tests/client/playwright-element.mjs` | NEW Gate 1 (20 checks, `{"ok":true,"steps":5}`) |
| `crates/veyra-devtools/tests/client/cdp-element.mjs` | NEW Gate 2 (`{"ok":true,"steps":6}`) |
| `crates/veyra-bidi/tests/client/puppeteer-locate-nodes-bidi.mjs` | Gate 3: step-4 flip ONLY + header comment |
| `docs/M54_PLAN.md` | (parent, pre-existing) |
| `docs/ELEMENT_RANGE_EVALUATION.md` | this file (§§1–6; §7 is the parent's) |

No frozen script changed except the step-4 flip.
`grep -rn "m54-" crates/` is 0. No `M54-DBG` debug output
remains (temporary `eprintln!`s in `load_images` were
removed after the diagnosis, §3.3).

### §3.2 — The Gate 0 debugging sessions (three test bugs, one real engine bug)

Gate 0 went 8/10 → 9/10 → 9/10 → 10/10 → 12/12 as the
failures were diagnosed one by one. Three were MY test's
mistakes, one was a real engine bug:

- **Test bug 1 — `collapse()` offset.** After
  `selectNodeContents(<p>)` the container is the ELEMENT,
  so offsets are CHILD indices: `collapse()` lands at
  offset 1 (one child), not char offset 8. Fixed the
  expectation; `toString()` after collapse is `""`.
- **Test bug 2 — `cloneRange` offset.** `c.setStart(
  c.startContainer, 5)` on an element container clamps to
  child count 1. The char-offset case needs the TEXT node:
  `setStart(t, 5)` on "Para One" → `"One"`. Fixed.
- **Test bug 3 — number sanitize.** `type` has NO setter
  in Veyra (pre-existing M38 behaviour), so `n.type =
  'number'` is a silent no-op and `'abc'` stays. The type
  must be set via `setAttribute('type', 'number')` — then
  the sanitize fires. Fixed the test; the engine was right.
- **Real bug — `common_ancestor` leaf rule.** A range
  with both boundaries in the same text node returned the
  text node as `commonAncestorContainer`; the DOM spec
  wants the PARENT. Fixed in `range.rs` (§2.4). The fresh
  range at the document root still returns `document`
  (element/document containers are returned as-is).

### §3.3 — The Gate 1 debugging sessions (three driver-level diagnoses)

Gate 1 went through three failures, each traced to the
driver's source (not guessed):

1. **`Node.contains` missing.** `page.$('text=Para One')`
   threw `TypeError: not a callable function` at
   `shouldSkipForTextMatching` — the driver calls
   `document.head.contains(element)` for every element.
   Added `Node.contains` on `node_proto` (§2.5.2). All
   seven global checks had already passed before this.
2. **The `text=Hidden` expectation was wrong.** The first
   draft asserted a `display:none` node's text must NOT
   match. The driver disagrees: `elementMatchesText`
   checks text only — there is NO visibility filter in the
   text query. In Chrome, `page.$('text=Hidden')` RETURNS
   the hidden element (the smallest element containing the
   text); visibility lives in `isElementVisible`, used by
   `isVisible()` / actions. The gate now asserts the handle
   IS returned (`#hidden`) AND that `isVisible()` reports
   it hidden while `#para` reports visible.
3. **The corrupt 1×1 PNG.** `img good` read
   `[true, 0, 0]` instead of `[true, 1, 1]`. A temporary
   `eprintln!` in `load_images` (removed afterwards)
   showed the truth: the data: fetch ERRORED and the http
   fetch decoded to `DecodeFailed` — the `cdp-preload`
   fixture PNG is corrupt (§1.3). Switched both gate
   scripts to the valid RGBA 1×1 from the loader test;
   Gate 1 went green on the next run.

### §3.4 — The Gate 3 debugging session (one driver-level diagnosis)

Gate 3 (`puppeteer_locate_nodes_flow`) failed with an
"Uncaught" page exception with an EMPTY message and no
`pageerror` event — the exception's message does not
survive Puppeteer's BiDi error path, so the cause had to
be found by elimination. Step-by-step probes over BiDi
proved every piece of the injected walk works in-page:
`typeof Element`, `contains`, `nodeName`, `childNodes`,
`isSuitableNodeForTextMatching`, `MutationObserver.observe`
with Puppeteer's exact options, WeakMap, generators, the
verbatim `textQuerySelectorAll` + `createTextContent`
(`FOUND 1 ids=P`), and NodeList iteration. The throw was
in `domSort`'s `DepthCalculator.calculate`, which runs
`node instanceof ShadowRoot` for every PQuery result —
and no `ShadowRoot` global existed (`ReferenceError:
ShadowRoot is not defined`, proven by a direct probe).
CSS selectors bypass PQuery (BiDi `locateNodes`), which
is why M53's `page.$('#x')` never hit it. Added the
`ShadowRoot` global (§2.5.3); Gate 3 went green on the
next run.

### §3.5 — The battery-forced test updates (two stale M38/M29 tests)

The full battery — not the gates — caught two tests whose
expectations the M54 contract had made stale. Both are TEST
fixes, not engine fixes; the engine behaved exactly as the
plan requires, and the M54 Gate 0 tests already pin that
behaviour. Each surfaced once, was fixed, and the battery
was relaunched from scratch (cargo's default fail-fast
across binaries means a failed run undercounts — see §4.4):

1. **`input_value.rs::selection_api_throws_on_non_input`
   (M38).** Expected `div.select()` to throw `"only
   supported"` — the M38 guard text. After the move,
   `div.select` is `undefined`, so the call throws
   `TypeError: not a callable function`. Worse, the test's
   tail asserted `div.value = 'x'` leaves `div.value ===
   undefined` — the exact behaviour M54 closes (own
   property now). Rewrote to the M54 contract: `select` /
   `setSelectionRange` are `undefined` on non-inputs,
   calling them throws mentioning "callable", `div.value`
   reads `undefined`, writing it creates an own property
   (`hasOwnProperty` true). Verified alone: 8/8.
   The `"only supported"` guard strings remain inside the
   moved accessors (bindings.rs:2017/2038) as unreachable
   defense in depth — they can never fire now, since the
   members only exist on input/textarea protos.
2. **`node_global.rs::node_prototype_identity` (M29).**
   Expected an element to reach `Node.prototype` in two
   hops (div → element_proto → node_proto). M54 inserts
   the per-tag + Element/HTMLElement protos: the chain is
   now four hops (div → HTMLDivElement.prototype →
   HTMLElement.prototype → Element.prototype →
   Node.prototype). Updated the test to assert every hop
   explicitly (direct proto, 2-hop HTMLElement, 3-hop
   Element, 4-hop Node). One self-inflicted slip on the
   first fix (claimed 2 hops = Element.prototype — it is
   HTMLElement.prototype), caught by the re-run and
   corrected. Verified alone: 12/12.

Both fixes are recorded here rather than silently folded
into the gate counts — the battery's job is to catch
exactly this, and it did.

## §4 — Gates

### §4.1 — Gate 0: Rust tests — GREEN, 12/12 + 4/4

`cargo test --offline -p veyra-js --test element_global`
(`~/workspace/m54-logs/gate0-element-global.log`):
**12/12 passed** — globals typeof/name; instanceof chain
incl. h2 → HTMLHeadingElement, td → HTMLTableCellElement,
thead → HTMLTableSectionElement, weirdtag →
HTMLUnknownElement; prototype identity (tag → HTMLElement →
Element → Node, constructor back-pointers); Illegal
constructor for Element/HTMLElement/HTMLDivElement/
HTMLInputElement/HTMLUnknownElement (new + plain call);
`new Range()` legal, plain `Range()` throws TypeError;
`div.value` own property (hasOwnProperty true, does not
leak to other divs, `div.type` undefined, `div.select`
undefined); input value model still works incl. `type=
number` sanitize via `setAttribute` (`type` has NO setter,
M38 pre-existing); Range boundaries (fresh range at
document root, setStart(document, 0) no-throw, toString
slicing, pull-along, selectNode/selectNodeContents,
collapse true/false, cloneRange independence,
setStartBefore/setEndAfter, commonAncestorContainer,
offset clamping); rects without hook → TypeError (range +
element, getBoundingClientRect + getClientRects);
shadowRoot null; img bare-runtime (absolute src, complete
false, natural 0; no-src complete true, src ""; setter
updates attribute, complete stays false); `Node.contains`
(self/descendant true, ancestor false, null false,
detached false, non-node → TypeError); `ShadowRoot`
global (typeof function, instanceof false, constructor
back-pointer, Illegal constructor both forms).

`cargo test --offline -p veyra-engine-api --test
element_range`
(`~/workspace/m54-logs/gate0-element-range-engine.log`):
**4/4 passed** — `/page-img.html` fixture (good 100×100
`/img.png`, 404 `/missing.png`, no-src, late-src set by
script after load to `/img.png?late=1`, deliberately NOT
the good img's URL so the per-URL map lookup must miss).
Proves the loader↔binding URL-key match: good → complete
true, natural 100×100; broken → complete true, natural 0;
no-src → complete true, src ""; late-src → src ends with
`/img.png?late=1`, complete false, natural 0. Range rects:
visible text range rect == parent `<p>` rect (non-empty);
getClientRects lengths 1/1/0 (para/range/hidden);
display:none range → zeros; collapsed range → zeros.

### §4.2 — Gate 1: Playwright `playwright-element.mjs` — GREEN, 5/5 steps (20 checks)

`{"ok":true,"steps":5}`
(`~/workspace/m54-logs/gate1-playwright-element.log`).
Steps: (1) globals typeof/instanceof/chain/Illegal-
constructor/Range-constructs/plain-Range-throws/
shadowRoot-null via one evaluate JSON report; (2)
`page.$('text=Para One')` + `getByText('Para Two')` GREEN
(exercises `isVisibleTextNode` → `createRange` end to
end); hidden-text + isVisible (`text=Hidden` IS matched,
`isVisible()` false — §3.3.2); (3) range rects
visible/hidden/lengths/toString; (4) img
good/broken/nosrc/late; (5) `div.value` own property +
`input.value` model.

### §4.3 — Gate 2: raw CDP `cdp-element.mjs` — GREEN, 6/6 steps

`{"ok":true,"steps":6}`
(`~/workspace/m54-logs/gate2-cdp-element.log`). Same
surface as Gate 1 via raw-WebSocket `Runtime.evaluate`
(returnByValue): globals/instanceof/chain, Illegal
constructors, `new Range()`, plain `Range()` TypeError,
shadowRoot null, range rects visible/hidden/lengths/
toString, img good/broken/nosrc/late, div.value own
property + input.value model.

### §4.4 — Gate 3: battery + regressions + fuzz — GREEN

**Regressions (unmodified scripts, sequential, idle VM,
logs in `~/workspace/m54-logs/regressions/`):**

- Gate 1 Playwright: **16/16** — the 15 frozen scripts
  (click, contexts, dom-mo, early-dcl, history,
  indexeddb, innertext, intercept, keyboard, multitab,
  network, screenshot-mo, stable, storage, touch) + new
  `playwright-element.mjs`.
- Gate 2 CDP: **26/26** — the 25 frozen scripts
  (contexts, dom, early-dcl, get-properties-enumerable,
  history, indexeddb, innertext, input-keyboard,
  input-mouse, intercept, layout-metrics,
  matches-closest, multitab, network, node-dispatch,
  node-global, node-isconnected, objectid-fresh, preload,
  raf-rect, return-by-value, screenshot-clip, storage,
  timer-tick, touch) + new `cdp-element.mjs`.
- BiDi: **21/21** (`cargo test --offline -p veyra-bidi
  --test integration`, log
  `~/workspace/m54-logs/regressions/bidi-integration.log`)
  — incl. the flipped `puppeteer_locate_nodes_flow`
  (Gate 3 proper: `cargo test --offline -p veyra-bidi
  --test integration puppeteer_locate_nodes_flow`, 1
  passed, 13.88 s, log `~/workspace/m54-logs/
  gate3-bidi-locate-nodes.log`; step 4 now asserts
  `page.$('::-p-text(Para One)')` returns the element
  with textContent `'Para One'`, machine-check block
  deleted).

**Battery (single full-workspace runs, sequential, idle
VM — post-M53 baselines: default 991, real-text 1011,
no-default (M51 sense) 991, stub 45, paint 36, bidi 42,
devtools 106. M54 adds 16 tests: 12 veyra-js Gate 0 + 4
engine-api Gate 0):**

| Suite | M53 | M54 | Log |
|---|---|---|---|
| default | 991 | **1007** | `battery-default.log` (73 binaries + 14 doc-test runs, 1007 passed, 0 failed) |
| real-text | 1011 | **1027** | `battery-realtext.log` (1027 passed, 0 failed) |
| no-default (M51 sense) | 991 | **1007** | `battery-nodefault.log` (1007 passed, 0 failed) |
| stub | 45 | **45** | `battery-stub.log` (45 passed, 0 failed — new tests are js-gated, 0 in stub) |
| paint | 36 | **36** | `battery-default.log` (9 lib + 17 display_list + 10 raster) |
| bidi | 42 | **42** | `battery-default.log` (lib 21 + integration 21) |
| devtools | 106 | **106** | `battery-default.log` (lib 5 + integration 101) |

- **Default 1007/0, real-text 1027/0, no-default
  1007/0** — exactly the predicted 991/1011/991 + 16,
  zero failures in any run. No known-flake re-runs were
  needed (no `m12_probe_layouts_stay_out_of_phases`,
  `measurer_counters_add_up`, or
  `engine_composite_scheduler_refuses_unchanged_frame`
  failure appeared).
- **Two failed battery runs first (§3.5).** The first
  full run stopped at `input_value` (exit 101, 46
  binaries in — cargo's default fail-fast across
  binaries); the second stopped at `node_global` (exit
  101, 52 binaries in). Both were stale-test
  expectations, fixed as described in §3.5, and the
  battery was relaunched from scratch each time. The
  final runs above are the clean ones (default
  04:43:37–04:45:44, real-text 04:45:44–04:48:07,
  no-default 04:48:07–04:53:20, stub 04:53:20–04:53:29).
- **True no-default 70/47 — unchanged.**
  `cargo test --offline -p veyra-engine-api
  --no-default-features --no-fail-fast`
  (`battery-true-nodefault.log`): 70 passed / 47 failed,
  exactly the M53 baseline; no new failure class (the 47
  are the pre-existing js-dependent tests without a `cfg`
  gate, failing with `JsError "JavaScript is disabled in
  this build (feature js off)"`). M54 adds no ungated
  tests to engine-api (`element_range.rs` is cfg-gated on
  network+resources+js).
- **M11 hashes unchanged.**
  `m11_style_hashes_unchanged` (`-p veyra-style --lib`):
  1 passed — style `0x6a9085a8656cf962` ✓.
  `m11_geometry_hashes_unchanged` (`-p veyra-layout
  --lib`): 1 passed — all six geometry hashes ✓.
  (Note: the first M11 attempt ran `-p veyra-engine-api
  --lib m11`, which matches nothing — 0 passed, 7
  filtered out. The hash tests live in veyra-style /
  veyra-layout, not engine-api.)
- **Fuzz 2000/2000, 0 panics.**
  `./target/release/veyra fuzz --iterations 2000
  --seed 42` (`fuzz.log`): `fuzz done: 2000 iterations,
  0 panics, slowest iteration 20867 µs (#0)`. Release
  binary rebuilt before the run (04:36, after the
  `contains`/`ShadowRoot` additions — the earlier
  release build at 04:15 predated them).
- **Incidents during the battery, honestly recorded:**
  (1) A backgrounded default run (the very first
  attempt) was killed mid-flight by a VM/cell restart
  at ~04:30 UTC — PID 1 and the hatch daemon both show
  start 04:30, the log froze at 13 binaries with no
  cargo process left. The run was restarted from
  scratch; nothing was salvaged from the partial log.
  (2) A `pkill -f run-battery.sh` matched the exec
  shell's own command line and SIGTERM'd it (the
  classic self-match; cf. the `pkill -f "veyra
  devtools"` lesson). The script was killed by exact
  PID afterwards and its orphaned `cargo test` child
  by exact PID; orphaned `rustc` children exited on
  their own within ~45 s. No second full run was ever
  started beside a live one.
- **`grep -rn "m54-" crates/` is 0.** No `M54-DBG`
  debug output remains.

## §5 — Limitations (honest, not regressions)

### §5.1 — Text-node ranges return the parent element's rect

The documented M54 approximation (§2.4): a range over text
returns the parent element's full rect; partial ranges do
NOT shrink it. Exact per-text-node fragment rects (and
partial-range shrinking) are a named follow-up — they need
fragment-level geometry the layout tree does not keep today.

### §5.2 — `src` set after load never fetches

The `src` setter updates the attribute only. `complete`
stays `false` and natural size 0 for the new URL until a
navigation loads it — even if the URL is already in the
image cache (the map is keyed by URL, so a late `src` that
happens to equal an already-loaded URL reads `complete`
from THAT load; the gate's late-src case deliberately uses
a never-fetched URL so the lookup must miss). Reactive img
fetch is a named follow-up.

### §5.3 — Tier 2 did not land

`Document` global, Range mutation methods,
`window.getSelection` / `Selection`, `createTreeWalker` +
`NodeFilter` (screenshots WITH style/caret/animation
options still throw), `HTMLInputElement.checked` / select
value/options — all still follow-ups, per the plan.

### §5.4 — `type` has no setter (pre-existing M38)

`input.type = 'number'` is a silent no-op; the type is
read from the attribute (`setAttribute` works). Not
changed in M54; the Gate 0 test documents it.

### §5.5 — `ShadowRoot` exists but shadow DOM does not

The global exists so `instanceof ShadowRoot` evaluates
to `false` instead of throwing. `Element.shadowRoot` is
always `null`; there is no `attachShadow`, no shadow tree,
no `DocumentFragment`.

## §6 — Files & logs

**Changed in this milestone** (§3.1 table): `range.rs`
(NEW), `runtime.rs`, `bindings.rs`, `lib.rs`
(veyra-js), `lib.rs` (engine-api), `element_global.rs`
(NEW, 12 tests), `element_range.rs` (NEW, 4 tests),
`server.rs` (`/page-img.html`), `playwright-element.mjs`
(NEW), `cdp-element.mjs` (NEW),
`puppeteer-locate-nodes-bidi.mjs` (step-4 flip only),
`input_value.rs` (M54-contract update, §3.5.1),
`node_global.rs` (4-hop chain update, §3.5.2).

**Logs** (`~/workspace/m54-logs/`):

- `gate0-element-global.log` — Gate 0 veyra-js 12/12
- `gate0-element-range-engine.log` — Gate 0 engine-api 4/4
- `gate1-playwright-element.log` — Gate 1 `{"ok":true,"steps":5}`
- `gate2-cdp-element.log` — Gate 2 `{"ok":true,"steps":6}`
- `gate3-bidi-locate-nodes.log` — Gate 3 `puppeteer_locate_nodes_flow` ok
- `gate3-bidi-direct.log` — Gate 3 direct run (superseded by the Rust-test run)
- `regressions/` — Gate 1 16 logs, Gate 2 26 logs, `bidi-integration.log` 21/21
- `battery-default.log` — 1007/0 (final clean run 04:43:37–04:45:44)
- `battery-realtext.log` — 1027/0
- `battery-nodefault.log` — 1007/0
- `battery-stub.log` — 45/0
- `battery-true-nodefault.log` — 70/47 (expected pre-existing failures)
- `battery-m11-style.log` / `battery-m11-geometry.log` — hash tests green
- `battery-m11.log` — the misdirected `-p veyra-engine-api --lib m11` run (0 matched)
- `fuzz.log` — 2000/2000, 0 panics
- `fix-input-value.log` — 8/8 after the §3.5.1 fix
- `fix-node-global.log` — 12/12 after the §3.5.2 fix
- `build-release2.log` — release rebuild 04:36 (1m 34s)
- `run-battery.sh` + `battery-progress.txt` + `run-battery.out` — the sequential battery driver
- `build-debug*.log`, `build-release.log`, `check-*.log` — build/check runs from the implementation phase

## §7 — Parent verification & DONE decision (parent)

**Verdict: DONE — verified independently by the parent
2026-11-10 ~12:10 WIB. Every number below was
re-measured by the parent from parent-rebuilt binaries
(debug + release); no builder figure was taken on trust.
Logs: `~/workspace/m54-logs-v/`.**

### §7.1 — Gates (parent runs, all green)

- **Gate 0:** `element_global` **12/12**,
  `element_range` **4/4** (`gate0-element-global.log`,
  `gate0-element-range.log`). The two battery-forced
  test updates re-run alone: `input_value` **8/8**,
  `node_global` **12/12** (`fix-input-value.log`,
  `fix-node-global.log`).
- **Gate 1:** `playwright-element.mjs`
  `{"ok":true,"steps":5}` (`gate1-playwright-element.log`).
- **Gate 2:** `cdp-element.mjs`
  `{"ok":true,"steps":6}` (`gate2-cdp-element.log`).
- **Gate 3:** `puppeteer_locate_nodes_flow` **1 passed**
  (`gate3-bidi-locate-nodes.log`) — the flipped step 4
  asserts the real `::-p-text` query.

### §7.2 — Regressions (parent runs, unmodified scripts)

- **Gate 1 Playwright: 16/16** — the 15 frozen scripts
  + new `playwright-element.mjs` (`regressions/`).
  Early-DCL holds at both levels (Playwright dclMs 3032
  < loadMs 3145; CDP dclAtMs 41 vs navAtMs 3026);
  storage `restoredViaPlaywright: true`.
- **Gate 2 CDP: 26/26** — the 25 frozen scripts + new
  `cdp-element.mjs` (`regressions/`).
- **BiDi: 4/4** — `puppeteer-contexts-bidi`,
  `puppeteer-test-bidi`, `puppeteer-test-mo`,
  `puppeteer-test-window-events` (`regressions/`).

### §7.3 — Battery (parent runs, sequential, idle VM)

| Suite | M53 baseline | M54 parent | Builder | Match |
|---|---|---|---|---|
| default | 991 | **1007/0** | 1007/0 | ✓ |
| real-text | 1011 | **1027/0** | 1027/0 | ✓ |
| no-default (M51 sense) | 991 | **1007/0** | 1007/0 | ✓ |
| stub | 45 | **45/0** | 45/0 | ✓ |
| paint | 36 | 36 (in default log) | 36 | ✓ |
| bidi | 42 | 42 (in default log) | 42 | ✓ |
| devtools | 106 | 106 (in default log) | 106 | ✓ |

Exactly the predicted +16 (12 veyra-js Gate 0 + 4
engine-api Gate 0), zero failures in every run. No
known-flake re-run was needed.

- **M11 hashes unmoved** (`m11-style.log`,
  `m11-geometry.log`): style `0x6a9085a8656cf962` ✓,
  all six geometry hashes ✓.
- **Fuzz 2000/2000, 0 panics** (`fuzz.log`, parent run
  on the parent-rebuilt release binary; slowest
  18891 µs #0 — slowest-iteration varies run to run,
  not a signal, same note as M53).
- **True no-default 70/47 — unchanged**
  (`battery-true-nodefault.log`, exit 101 as expected:
  the 47 are the pre-existing js-dependent tests with
  no `cfg` gate). No new failure class; M54 adds no
  ungated tests to engine-api.

### §7.4 — Claims re-verified from source (not from the eval)

- **`Node.contains` was genuinely forced by the driver:**
  Playwright `coreBundle.js` `shouldSkipForTextMatching`
  is `document.head && document.head.contains(element)`
  (parent read the function). The audit missed it; the
  builder found it by Gate 1 failure and traced it to
  the source. Correct call.
- **`ShadowRoot` was genuinely forced by the driver:**
  Puppeteer `PQuerySelector.js:131` and
  `PierceQuerySelector.js:18,44` run `node instanceof
  ShadowRoot` (parent grepped the Puppeteer tree).
  Playwright itself never checks it (`str.count` −1).
  Correct call — and it explains the empty-message
  "Uncaught" failure mode precisely.
- **The corrupt preload PNG is real (parent's own
  check):** decoding the base64 at
  `cdp-preload.mjs:57–60` gives IDAT CRC stored
  `0xefa2a75b` vs calculated `0xabdf76ae`, zlib fails
  "incorrect data check" — the EXACT numbers the
  builder reported. The preload gate still passes
  (timing only, verified in the parent's 26/26 run).
  The fixture is left untouched per scope; fixing it is
  a named follow-up.
- **The two updated old tests are justified contract
  updates, read by the parent** — not weakenings:
  `selection_api_throws_on_non_input` now pins the
  M54 contract (`select`/`setSelectionRange` undefined
  on divs, call throws "callable", `div.value` write
  creates an own property with `hasOwnProperty`);
  `node_prototype_identity` now asserts every hop of
  the 4-hop chain by name (div → HTMLDivElement →
  HTMLElement → Element → Node). Both are STRONGER
  assertions than the versions they replace.
- **Step-4 flip verified in the script:** the
  machine-check block is gone; step 4 asserts
  `page.$('::-p-text(Para One)')` returns the element
  with textContent `'Para One'`. Header comment updated.
- **`common_ancestor` leaf rule read in `range.rs:197`:**
  same text/comment node on both sides → parent,
  with the spec comment. The fix is real and scoped.
- **`grep -rn "m54-" crates/` = 0.** No frozen script
  changed except the step-4 flip. No stray veyra
  processes after the runs.

### §7.5 — Deviations: all accepted

§2.5.1–§2.5.6 are accepted as recorded: `setSelectionRange`
moves with the input family (obvious); `Node.contains`
and the `ShadowRoot` global are driver-forced, gated,
and minimal (no shadow DOM, no `attachShadow`, no
`check()`); the PNG correction uses the loader test's
valid image and leaves the preload fixture alone;
the `common_ancestor` fix is a real spec bug found by
Gate 0. Tier 2 did not land, per the plan. The
text-node-range parent-rect approximation (§5.1) and
the no-reactive-fetch `src` setter (§5.2) stand as
documented limitations with honest gates (behaviour
assertions, not exact rects).

### §7.6 — Count correction (parent's own record)

The compacted conversation summary said the post-M53
Gate 2 suite was 24 scripts. That was a miscount: the
summary's OWN list names 25 scripts, and the parent
counted 25 frozen CDP scripts + the new `cdp-element`
= 26 in this run. The builder's 26/26 is correct; the
"24" was the parent's record error, corrected here.
(M53's own regression claim of 24 Gate 2 scripts was
likewise one short of the file list — the scripts
themselves all passed then and now.)

### §7.7 — Named follow-ups (from this milestone)

- Fix the corrupt 1×1 PNG fixture in `cdp-preload.mjs`
  (IDAT CRC wrong, zlib fails Adler-32 — proven above);
  the preload gate measures timing only, so this is
  hygiene, not a behaviour fix.
- Exact per-text-node fragment rects for Range +
  partial-range shrinking (needs fragment-level
  geometry keyed by text node).
- `Document` global, `DOMRect` (+ real
  `getClientRects` fragment lists), `createTreeWalker`
  + `NodeFilter` (screenshots WITH style/caret/
  animation options still throw), `window.getSelection`
  / `Selection`, `isContentEditable` + contenteditable
  typing, Range mutation methods, reactive img fetch on
  `src` set, `HTMLInputElement.checked` / `check()` /
  `selectOption()` (El-decided future work).
- The 47 ungated js-dependent tests in the true
  no-default configuration (unchanged since M52).
- `type` has no setter (pre-existing M38 behaviour,
  §5.4).
