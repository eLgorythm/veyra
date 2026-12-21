# M58 — Global `Document` + `getSelection` + `createTreeWalker` + `DOMRect`

**Status: DONE — verified by parent 2026-11-10 ~17:30 WIB.**
Authorized by El 2026-11-10 13:35 WIB ("oke selesaikan
semua" — chain M56→M59, no fresh pick between steps).
Post-M57 baselines (parent-verified for the default run;
full battery still running at plan time, builder numbers
to be confirmed by the parent): default 1036,
real-text 1056, no-default 1036, stub 45, paint 38,
bidi 42, devtools 106, true no-default 70/47, M11 hashes
unchanged, fuzz 2000/2000, regressions 57/57 (19 Gate 1
+ 29 Gate 2 + BiDi 6; named suite 54 + 3 extras).**

## §0. Audit (parent, verified from source)

### Driver needs (Playwright-core 1.65.0, `coreBundle.js`)

- **`document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT)`**
  (1 occurrence): the screenshot path (`collectRoots`) walks
  every element looking for shadow roots — it runs when
  `screenshotStyle || hideCaret || disableAnimations`, i.e.
  `page.screenshot({ caret: 'hide' })` and `screenshot({ style })`
  hit it. Without `createTreeWalker` the injected script throws
  and the screenshot fails. The loop uses `walker.currentNode`
  + `walker.nextNode()` only, but the spec surface is small.
- **`window.getSelection()`** (2 occurrences): the `selectText`
  path — `range.selectNodeContents(element)`, then
  `element.ownerDocument.defaultView.getSelection()`,
  `removeAllRanges()`, `addRange(range)`. Same snippet reads
  `focusTarget.isContentEditable` while ascending to the
  editable ancestor. `rangeCount` (1 occurrence) is the
  verification read. **M58 unlocks Playwright
  `locator.selectText()`.**
- **`new DOMRect(box.x, box.y, box.width, box.height)`**:
  `toDOMRect(box)` in the highlight/tooltip path constructs a
  real `DOMRect` — so `DOMRect` must be a **constructible**
  global. `getBoundingClientRect()` returning a plain object
  is invisible to the driver today (it only reads
  `.top/.left/.width/.height`), but `instanceof DOMRect`
  checks in page scripts fail — and the M54 follow-up
  explicitly put real `DOMRect` in M58.
- `document.defaultView` EXISTS (M37, `bindings.rs:2873`) —
  only `getSelection()` is missing. `NodeFilter` does not
  exist. `Selection` does not exist.

### What exists today

- `document` has a dedicated proto (`build_document_proto`,
  `bindings.rs:2700`, built on the node proto) with
  `getElementById` etc. — but there is **no `Document`
  global**, so `document instanceof Document` throws
  `ReferenceError` and `document.constructor` is not
  `Document`. The `Node`/`Element`/`Range` globals are
  installed in `install_globals` (`bindings.rs:5874`) via
  `build_abstract_constructor` ("Illegal constructor" —
  `bindings.rs:4363, 5964`); `Document` follows the same
  pattern. `document.nodeType` is 9 already.
- `Element.getBoundingClientRect()` (M35, `bindings.rs:2365`)
  and `Element.getClientRects()` (M54, `:2380`) and
  `Range.getBoundingClientRect()` (`range.rs:614`) all return
  **plain objects** built by `rect_object` (`bindings.rs:2179`,
  x/y/width/height + top/right/bottom/left). No `DOMRect`
  exists. `getClientRects` returns a 1-element array (the
  border box) — real fragment lists are still out of scope
  (M54 follow-up, carried).
- `Range` lives in `range.rs` (M54): `RangeState { start,
  start_offset, end, end_offset }` (NodeRef + offset).
  `createRange` at `bindings.rs:2799`. **No mutation methods
  exist** (`selectNodeContents`, `selectNode`, `setStart`…
  all absent). `range.rs:28` notes the contenteditable
  typing path is dormant because `isContentEditable` does
  not exist.
- `isContentEditable` is NOT built (`bindings.rs:642` comment
  says so — "plan §8"); the focusable check at `:658` reads
  the `contenteditable` attribute directly.
- `history.state` identity (M57 §7 finding, NOT M58 scope):
  M57's `get_state` converts the stored `IdbValue` anew on
  every read, so `history.state === history.state` is `false`
  for object states; Chrome caches the deserialized value per
  document. Carried as a follow-up (§6).

## §1. Scope

### Tier 1 (must)

1. **Global `Document`**: abstract constructor
   ("Illegal constructor" on `new` and on plain call),
   `Document.prototype` IS the document proto (the object
   `build_document_proto` already builds — rewire it, do not
   build a second proto), chain `Document` → `Node` →
   `EventTarget`; `document instanceof Document` true,
   `document.constructor === Document`,
   `Document.prototype.constructor === Document`.
2. **`DOMRect` + `DOMRectReadOnly`**: both constructible
   globals (`new DOMRect(x, y, width, height)` and
   `new DOMRectReadOnly(...)`, all args default 0, coerced
   with `to_number`); accessors `x`/`y`/`width`/`height`/
   `top`/`right`/`bottom`/`left` (top=y, left=x,
   right=x+width, bottom=y+height); `toJSON()` returning
   the plain `{x, y, width, height, top, right, bottom,
   left}`; chain `DOMRect` → `DOMRectReadOnly` →
   `Object.prototype`; `DOMRect`'s x/y/width/height are
   settable (recomputing top/right/bottom/left),
   `DOMRectReadOnly`'s are read-only. `getBoundingClientRect`
   (Element + Range) and `getClientRects` return `DOMRect`
   instances with the SAME numbers as today (only the
   wrapper changes — the M35/M54 geometry is untouched).
3. **`window.getSelection()` + `document.getSelection()`**:
   the SAME singleton `Selection` per window/document
   (both calls return the identical object). `Selection` is
   NOT constructible (`new Selection()` throws, like
   Chrome). Members: `rangeCount`, `getRangeAt(i)`
   (out-of-range throws — builder checks the existing error
   convention and records the exact type), `addRange(range)`,
   `removeAllRanges()`, `toString()` (concatenated text of
   the ranges — `textContent` semantics; Chrome uses
   rendered text, so document the approximation),
   `anchorNode` / `anchorOffset` / `focusNode` /
   `focusOffset` / `isCollapsed` (empty selection:
   all `null` / 0 / `true`), `collapse(node, offset)`.
   `addRange` replaces the selection when the range's
   document differs (throw — record the convention) and
   otherwise replaces the current range(s) per the single-
   range behaviour Veyra supports (multi-range selections
   are a follow-up — Chrome allows them, Veyra keeps one;
   document it).
4. **`Range.selectNodeContents(node)` + `Range.selectNode(node)`**:
   `selectNodeContents` sets start=(node, 0),
   end=(node, childCount); `selectNode` sets
   start=(parent, index), end=(parent, index+1). Both throw
   when the node belongs to another document (Veyra has one
   document per tab — record the check) and when called on a
   `DocumentType` node (spec; the builder records the exact
   error). Other Range mutation methods stay out (§6).
5. **`document.createTreeWalker(root, whatToShow, filter?)` +
   `NodeFilter` global**: constants `SHOW_ALL` (0xFFFFFFFF),
   `SHOW_ELEMENT` (0x1), `SHOW_ATTRIBUTE` (0x2),
   `SHOW_TEXT` (0x4), `SHOW_CDATA_SECTION` (0x8),
   `SHOW_ENTITY_REFERENCE` (0x10), `SHOW_ENTITY` (0x20),
   `SHOW_PROCESSING_INSTRUCTION` (0x40), `SHOW_COMMENT`
   (0x80), `SHOW_DOCUMENT` (0x100), `SHOW_DOCUMENT_TYPE`
   (0x200), `SHOW_DOCUMENT_FRAGMENT` (0x400),
   `SHOW_NOTATION` (0x800) + `FILTER_ACCEPT` (1),
   `FILTER_REJECT` (2), `FILTER_SKIP` (3). `TreeWalker`:
   `root`, `whatToShow`, `filter`, `currentNode` (get/set),
   `parentNode()`, `firstChild()`, `lastChild()`,
   `previousSibling()`, `nextSibling()`, `previousNode()`,
   `nextNode()`. Traversal walks the veyra-dom tree
   (children via the DOM, not layout children); `whatToShow`
   is a bitmask (a node's kind bit must be set); an optional
   `filter` object with `acceptNode(node)` is honoured
   (ACCEPT = visit, SKIP = skip the node but visit its
   children, REJECT = skip the node and its children).
   `root` must be a Node (throw otherwise — record the
   error). No shadow DOM exists, so shadow-root traversal
   is a no-op by construction.
6. **`Element.isContentEditable`**: accessor — the
   `contenteditable` attribute `"true"`/`""` → `true`,
   `"false"` → `false`, absent/`"inherit"` → the parent
   element's value (walk up; the document → `false`).
   (The driver's focus logic reads it; the attribute-only
   check at `bindings.rs:658` keeps working.)

### Tier 2 (land if cheap; otherwise named follow-up)

- `DOMRect.fromRect(rect)` static (one line on top of the
  constructor).
- `Selection.selectAllChildren(node)` (one line on top of
  `addRange` + `selectNodeContents`).

### Explicitly OUT of scope

- Remaining Range mutation methods (`setStart`/`setEnd`/
  `setStartBefore`/`setEndBefore`/`setStartAfter`/
  `setEndAfter`/`collapse`/`cloneContents`/`extractContents`/
  `deleteContents`/`insertNode`/`surroundContents`/
  `compareBoundaryPoints`/`cloneRange`/`detach`).
- `Selection.extend` / `setBaseAndExtent` /
  `deleteFromDocument` / multi-range selections /
  `Selection` direction (`anchorNode` before `focusNode`
  vs after — Veyra keeps anchor=start, focus=end; document
  it).
- Real `getClientRects` fragment lists (still one rect —
  the border box).
- Contenteditable typing / `beforeinput` / `input` events
  from typing (the dormant path in `range.rs:28` stays
  dormant).
- `history.state` identity caching (M57 follow-up, §6).
- Any change to M35/M54 geometry numbers or M11 hashes.

## §2. Design notes for the builder

- **Follow the M54 global pattern**: `build_abstract_constructor`
  for `Document` (Illegal constructor) and for
  `DOMRectReadOnly`/`DOMRect` (constructible — read how
  `Range`'s ctor is built at `bindings.rs:6133` for the
  constructible shape); `NodeFilter` is a plain namespace
  object (constants only, no constructor — like `Node`'s
  constants if they exist as a pattern, else a frozen
  plain object; builder picks the existing shape and
  records it). `Selection` is NOT constructible — its
  "constructor" throws like `Document`'s, and the singleton
  is created per window at runtime setup (store it in
  `HostState` like the other per-window state; `window` and
  `document` both return the same object).
- **`DOMRect` data**: hold the four numbers in a Rust struct
  (`DomRectData`, same `JsData` shape as `RangeData`) so
  `instanceof` works and the accessors read live values;
  `top/right/bottom/left` are computed accessors. The
  `rect_object` helper stays for any plain-object path that
  still needs it (builder greps its callers first — do not
  leave a dead helper behind without saying so).
- **Selection state**: one `Option<Rc<RefCell<RangeState>>>`
  in `HostState` (the selected range, or `None`). `addRange`
  clones the passed range's boundaries (do NOT alias the
  caller's Range object — mutating the original range after
  `addRange` must not move the selection; Chrome copies the
  boundaries). `toString()` walks the selected range's
  covered text nodes and concatenates their `textContent`
  (reuse the text gathering the engine already has for
  `innerText`/`textContent` — do not write a third text
  walker; document that whitespace is NOT collapsed, unlike
  Chrome's rendered-text behaviour).
- **TreeWalker traversal**: implement the spec's
  `traverseChildren` / `traverseSiblings` loop over the
  veyra-dom tree (`NodeRef` children). `currentNode` setter
  accepts any Node (no whatToShow check — spec). The filter
  callback is a JS function OR an object with `acceptNode` —
  accept both shapes (spec allows both); a filter that throws
  propagates the throw. `whatToShow` defaults to `SHOW_ALL`
  when omitted/`undefined`.
- **`getBoundingClientRect` conversion**: the three call sites
  (Element, Range, getClientRects) keep their hook logic and
  numbers; only the returned object changes from
  `rect_object(...)` to `new_dom_rect(ctx, x, y, w, h)`.
  The no-hook `TypeError` behaviour is unchanged.
- **Do NOT** change any layout/geometry code, do NOT touch
  `HistoryEntry`/history state, do NOT add a shadow DOM.

## §3. Gates (all must be green; builder writes them)

- **Gate 0 — Rust tests.**
  - `Document` global: `document instanceof Document`,
    `document.constructor === Document`,
    `Document.prototype.constructor === Document`,
    `new Document()` throws Illegal constructor,
    `Document.prototype` chain (`Document` → `Node`).
  - `DOMRect`/`DOMRectReadOnly`: construction defaults
    (all 0), `new DOMRect(1,2,3,4)` accessors incl.
    top/right/bottom/left, `toJSON()` shape, settable vs
    read-only, `instanceof` chain (`rect instanceof
    DOMRect`, `rect instanceof DOMRectReadOnly`),
    `getBoundingClientRect() instanceof DOMRect`.
  - `TreeWalker`: traversal order over a mixed tree
    (elements + text + comments), `whatToShow` filtering
    (SHOW_ELEMENT skips text, SHOW_TEXT skips elements),
    filter ACCEPT/SKIP/REJECT semantics, `currentNode`
    get/set, `parentNode`/`firstChild`/`lastChild`/
    `previousSibling`/`nextSibling`/`previousNode`/
    `nextNode` round-trip (walk to the end, walk back).
  - `Selection`: `getSelection() === getSelection()`,
    `document.getSelection() === window.getSelection()`,
    `new Selection()` throws, `rangeCount` 0 initially,
    `addRange` → `rangeCount` 1, `getRangeAt(0)` returns
    the range, `getRangeAt(1)` throws, `toString()` equals
    the element text, `removeAllRanges()` → 0,
    `collapse(node, 2)` → anchor/focus = (node, 2),
    `isCollapsed` true/false, `anchorNode`/`focusNode`
    after `selectNodeContents`.
  - `Range`: `selectNodeContents` boundaries (start 0,
    end childCount), `selectNode` boundaries (parent
    index / index+1).
  - `isContentEditable`: `"true"`/`""` → true, `"false"`
    → false, absent → false, inherited from an editable
    parent → true.
- **Gate 1 — Playwright.** NEW `playwright-selection.mjs`:
  (1) `document instanceof Document` + `Document`
  constructor shape; (2) `getBoundingClientRect() instanceof
  DOMRect` + `getClientRects()[0] instanceof DOMRect` +
  `new DOMRect(1,2,3,4)` numbers; (3) `createTreeWalker`
  order + `NodeFilter.SHOW_ELEMENT` + a filter that
  rejects a subtree; (4) `page.locator('#p').selectText()`
  → `getSelection().toString()` equals the paragraph text,
  `rangeCount` 1, `anchorNode` is the paragraph's first
  text node; (5) `page.screenshot({ caret: 'hide' })`
  succeeds (the `collectRoots` walker path — it throws
  `ReferenceError` without `createTreeWalker`); (6)
  `isContentEditable` on a `contenteditable` element and
  its plain child.
- **Gate 2 — raw CDP.** NEW `cdp-selection.mjs`: same
  surface via `Runtime.evaluate` (Document/DOMRect/
  TreeWalker/Selection/selectNodeContents/isContentEditable
  assertions) + `Page.captureScreenshot` succeeds.
- **Gate 3 — BiDi/Puppeteer.** NEW
  `puppeteer-selection-bidi.mjs` (in
  `crates/veyra-bidi/tests/client/`): same surface via
  `script.evaluate` (BiDi evaluate path for the new APIs)
  + a JS-driven selection round-trip (`selectNodeContents`
  + `addRange` + `toString()` over BiDi) + a BiDi
  screenshot.
- **Regressions (must stay green, unmodified):** Gate 1 19,
  Gate 2 29, BiDi 6 (post-M57 named suite) + the 3 extras
  (`playwright-probe`, `playwright-test`,
  `playwright-wikipedia`) + the new M58 gates. Pay special
  attention to `playwright-element.mjs` / `cdp-element.mjs`
  (M54 — the element proto gains `isContentEditable`),
  `playwright-screenshot-mo.mjs` / `cdp-screenshot-clip.mjs`
  (the rect wrapper changes), `playwright-history-js.mjs` /
  `cdp-history-js.mjs` (M57 — untouched), and the
  `getBoundingClientRect` assertions in the M35 gates
  (`cdp-raf-rect.mjs` — the numbers must not move, only
  the wrapper).

## §4. Battery + guardrails (parent-verified baselines)

- Post-M57 baselines (parent default run confirmed 1036/0;
  builder's full battery in `~/workspace/m57-logs/`,
  parent rerun in `~/workspace/m57-logs-v/` — the parent
  confirms the remaining counts in §7 before the builder
  starts): **default 1036, real-text 1056, no-default
  1036, stub 45, paint 38, bidi 42, devtools 106,
  true no-default 70/47.** New tests ADD to the counts;
  a DROP is a regression until proven otherwise.
- **Battery driver (MANDATORY):** copy the parent's fixed
  driver `~/workspace/m57-logs-v/run-battery.sh` to
  `~/workspace/m58-logs/` and use it — workspace runs with
  `--no-fail-fast`, m11 via `veyra-style` + `veyra-layout`.
  Do NOT write a fresh driver.
- **M11 hashes must not move** (style
  `0x6a9085a8656cf962`, flex-grid `0xcb0928bc735737b3`;
  geometry layout-1000 `0x4ce347036db9a169`,
  layout-10000 `0x4b8561e050956a0d`, layout-block
  `0x8c6fc9f7a14434c7`, layout-flex100
  `0xbe223f555cf2551a`, layout-grid10x10
  `0xd91d7e71817466e3`, layout-flex-in-grid
  `0x096f805fbe8b3dbc`).
- **Fuzz 2000/2000, 0 panics** (`./target/release/veyra
  fuzz --iterations 2000 --seed 42`).
- True no-default (`-p veyra-engine-api` alone,
  `--no-fail-fast`): post-M57 baseline **70 passed /
  47 failed** — all failures pre-existing js-dependent
  tests with no `cfg` gate. No new failure class.
- Run suites SEQUENTIALLY on the idle VM (M53 orphan
  lesson). The known flake
  `m12_probe_layouts_stay_out_of_phases` may fail a run
  once — confirm by isolated re-run, do not chase it.
- `grep -rn "m58-" crates/` must be 0; no frozen script
  changed.

## §5. Files the builder will most likely touch

- `crates/veyra-js/src/bindings.rs` — `Document` global +
  `Document.prototype` rewire, `DOMRect`/`DOMRectReadOnly`
  globals, `NodeFilter`, `getSelection` (window +
  document), `isContentEditable`, the three rect call
  sites (Element/Range/getClientRects).
- `crates/veyra-js/src/range.rs` — `selectNodeContents` /
  `selectNode`.
- `crates/veyra-js/src/selection.rs` (NEW, if the builder
  splits it out) or `bindings.rs` — `Selection` singleton
  + `toString()` text walk.
- `crates/veyra-js/src/treewalker.rs` (NEW, if the builder
  splits it out) or `bindings.rs` — `TreeWalker` +
  traversal loop.
- `crates/veyra-js/src/runtime.rs` — `HostState` selection
  slot (if the singleton lives there).
- `crates/veyra-devtools/tests/client/playwright-selection.mjs`
  (NEW), `cdp-selection.mjs` (NEW).
- `crates/veyra-bidi/tests/client/puppeteer-selection-bidi.mjs`
  (NEW).
- `docs/SELECTION_EVALUATION.md` (NEW) — the eval doc,
  §§1–6 by the builder; parent writes §7.

## §6. Named follow-ups (NOT this milestone)

- Remaining Range mutation methods (`setStart`/`setEnd`/
  `setStartBefore`/`setEndBefore`/`setStartAfter`/
  `setEndAfter`/`collapse`/`cloneContents`/
  `extractContents`/`deleteContents`/`insertNode`/
  `surroundContents`/`compareBoundaryPoints`/
  `cloneRange`/`detach`).
- `Selection.extend` / `setBaseAndExtent` /
  `deleteFromDocument` / multi-range selections /
  selection direction.
- Real `getClientRects` fragment lists.
- Contenteditable typing / `beforeinput` / `input` events.
- `history.state` identity caching (M57 §7 finding:
  `history.state === history.state` is `false` for object
  states — Chrome caches the deserialized value per
  document).
- `DOMRect.fromRect` (if Tier 2 does not land),
  `Selection.selectAllChildren` (if Tier 2 does not land).
- Carried over (unchanged): `values`-maps audit (661,032
  entries), 304 heuristic freshness, architecture-review
  recs 2 + 3, storage Proxy `defineProperty` trap,
  multi-tab same-context external-sheet loss (M47),
  `browserContext.route()` fan-out, JS `fetch()`
  interception, `Page.navigate` reply-at-DCL, innerText
  cross-node whitespace collapse, OPFS + service workers,
  IDB cursor advance/delete/update + onversionchange +
  deleteObjectStore gate coverage, bfcache, CreateTarget
  double-blank, memory-served traversal bypassing Fetch
  interception, the 47 ungated js-dependent true-no-default
  tests, evaluate-on-never-navigated-blank-tab Playwright
  hang, `Target.attachToBrowserTarget` (newCDPSession), an
  XPath engine, an accessibility tree, iframes/sub-frames,
  shadow DOM, immediate Boa-side ref release in
  `script.disown`, exact per-text-node fragment rects for
  Range + partial-range shrinking (M54), reactive img fetch
  on `src` set (M54), `HTMLInputElement.checked` / `check()` /
  `selectOption()` / `setInputFiles()`, the corrupt 1×1 PNG
  fixture in `cdp-preload.mjs:57`, select width = longest
  option + arrow + `optgroup` labels (M55 divergence),
  per-type input widths, `type=file` rendering, `datalist`,
  `fieldset`/`legend` layout, UA padding/border/font styling
  for controls, form submission, `ismap`/`usemap` click
  coordinates, `alt`-text rendering, broken-image icon
  rendering.
