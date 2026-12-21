# M54 — Global `Element` / `HTML*` constructors + `document.createRange`

**Status: DONE — verified by parent 2026-11-10 ~12:10 WIB
(see `docs/ELEMENT_RANGE_EVALUATION.md` §7). Build complete.
Authorized by El's chain "Lanjutkan semua gap nya"
(2026-11-10 03:34:10 WIB) — M54 is next after M53 in
that chain.**

## §0. Audit (parent, verified from source)

### What is unbuilt

Only ONE node global exists: `Node` (M29,
`build_node_constructor`, bindings.rs:3888; installed at
bindings.rs:5529). There is NO `Element`, NO
`HTMLElement`, NO `HTML*Element`, NO `Range`, NO
`document.createRange`, NO `Element.getClientRects`,
NO `Element.shadowRoot`, NO `HTMLImageElement.complete` /
`naturalWidth` / `naturalHeight` / `.src`, NO
`document.createTreeWalker` / `NodeFilter`, NO
`window.getSelection`. All element wrappers share ONE
`__element_proto` (`prototype_for`, bindings.rs:872 —
every `NodeKind::Element` maps to it); `__document_proto`
and `__node_proto` are the only other node protos.
`document.createElement` / `createTextNode` /
`createComment` / `documentElement` / `head` / `body` /
`ownerDocument` all EXIST (bindings.rs:2471–2518, 1702).

### The client contract (playwright-core 1.65.0, read from
`crates/veyra-devtools/tests/client/node_modules/`)

`coreBundle.js` (one giant line; counts by `str.count`):

- `instanceof Element`: 8× — `playwright.selector(element)`
  / `playwright.locator(element)` (throw unless Element),
  `getBoundingBox` (`element instanceof Element` AND
  `element.getClientRects().length === 0` → null),
  visibility checks (`node instanceof Element` →
  `"error:notvisible"`), shadow collection
  (`node instanceof Element ? node.shadowRoot : null`),
  `ElementHandle` adoption.
- `instanceof HTMLFormElement`: 1× — tag-name logic
  (`FORM`).
- `instanceof HTMLInputElement` (4×) / `HTMLTextAreaElement`
  (2×) — aria-selected, text matching (submit/button/reset
  `root.value`), `_insertText` (`selectionStart` /
  `value.length`).
- `instanceof HTMLElement`: 1× — contenteditable typing
  (`element instanceof HTMLElement &&
  element.isContentEditable`, then `window.getSelection()`
  + `range`).
- `instanceof Node`: 1× — `selectOption`
  (`optionToSelect instanceof Node`).
- `instanceof HTMLDivElement / HTMLSpanElement /
  HTMLAnchorElement / HTMLButtonElement /
  HTMLUnknownElement / Document`: 0× — the driver never
  checks them; they are user-facing completeness only.
- `createRange`: 3×, ALL load-bearing or gated:
  1. `isVisibleTextNode(node)` (text engine): `const
     range = document[kTextNodeRange] ??=
     document.createRange(); range.selectNode(node);
     const rect = range.getBoundingClientRect();
     return rect.width > 0 && rect.height > 0;
     range.setStart(document, 0); range.collapse(true);`
     — THIS is what `text=...` / `getByText` need.
  2. Contenteditable focus path: `createRange` +
     `selectNodeContents` + `getSelection()`.
  3. Contenteditable typing: `createRange` +
     `selectNodeContents` + `collapse(true)` +
     `range.deleteContents()`.
  Paths 2–3 are dormant: `isContentEditable` is NOT built
  (bindings.rs:641 comment), so the `instanceof
  HTMLElement && isContentEditable` guard is false.
- `getClientRects`: 4× (incl. the `getBoundingBox`
  path above).
- `createTreeWalker` (1×) / `NodeFilter` (2×): ONLY in
  `inPagePrepareForScreenshots` → `collectRoots`, called
  ONLY when `screenshotStyle` / `hideCaret` /
  `disableAnimations` / `syncAnimations` is set. Plain
  `page.screenshot()` early-returns BEFORE it — that is
  why M26 is green without it. Screenshots WITH those
  options throw today — named follow-up, NOT Tier 1.
- `shadowRoot`: 57×, always guarded as `node instanceof
  Element ? node.shadowRoot : null` — `undefined` works
  today (falsy), `null` is the correct value.

### The client contract (puppeteer-core 25.16.0, BiDi)

- `ElementHandle.contentFrame()` (BiDi `ElementHandle.js`
  :150): `element instanceof HTMLIFrameElement ||
  element instanceof HTMLFrameElement` — so BOTH
  constructors must exist even though no sub-frame ever
  loads (the check is `instanceof` only).
- `page.$('::-p-text(...)')`: the injected text query
  does `node instanceof Element` — PROVEN blocked in M53
  (`typeof Element === "undefined"`, raw-BiDi probe).
  **M54 MUST flip Gate 1 step 4 of
  `puppeteer-locate-nodes-bidi.mjs` back to the real
  `::-p-text` assertion** — the script machine-checks the
  block (lines 123–138: asserts the throw AND that
  `typeof Element` is still `"undefined"`, failing hard
  with "M54 landed, flip step 4 to the real ::-p-text
  assertion").

### The shared-proto problem (M38 §3 deviation, to CLOSE)

`value` / `type` / `defaultValue` / `selectionStart` /
`selectionEnd` / `select()` live on the SHARED
`__element_proto` (bindings.rs:2130–2300 region). The
M38 comment there already says the accessor belongs on
`HTMLInputElement.prototype`, not `Element.prototype` —
and Veyra's shared proto SWALLOWS `div.value = x`
instead of creating an own property (Chrome behaviour).
M54 fixes this by moving the input/textarea members to
per-tag protos. `focus` / `blur` stay on `element_proto`
(all elements chain through it — no behaviour change).
No `checked` / `selected` / `disabled` accessors exist
(M38's focus model reads the `disabled` ATTRIBUTE
directly, bindings.rs:648) — `check()` / `selectOption`
are future work decided by El, NOT in this chain; do NOT
build them here.

### The image state (M50 gap, verified)

- `ImageCache.intrinsic_size(ctx, url)` exists
  (`crates/veyra-resource/src/cache.rs:73`) — `Some((w,
  h))` ONLY when decoded successfully. Decode failure is
  recorded as a loader error, NOT cached; fetch failure
  leaves nothing cached.
- `Engine::load_images` (engine-api lib.rs:3494) fetches +
  decodes `<img src>` at document load (batch 2,
  concurrent, M44) into the cache keyed by
  `(context, url)`.
- There is NO per-URL "attempted and failed" record the
  JS runtime can read today. The JS binding needs one:
  a per-tab image-state map (`url → Loaded(w, h) |
  Failed`), populated in `load_images`, shared into the
  runtime the SAME WAY as the layout hook — the engine
  clones `tab.geometry_map` into a `LayoutHook` closure
  at runtime build (lib.rs:1236–1244); the image map
  follows that pattern (new hook or a shared
  `Rc<RefCell<…>>`).
- `img.src` SETTER after load does NOT trigger a fetch:
  the engine is single-threaded, `evaluate` is
  synchronous, there is no sync fetch from a binding.
  The setter updates the attribute only; `complete`
  stays `false`, natural size stays 0. Document it;
  reactive img fetch on `src` set is a named follow-up.

### The Range geometry problem (verified, decides the design)

Text nodes have NO geometry entries anywhere:

- `refresh_geometry_map` (`dom.rs:273`): `own` = each DOM
  node's border box; `frags` = union of line-fragment
  rects, keyed by `frag.node` pointer. For
  `display == Inline` the map stores the fragment union,
  else the border box.
- `collect_geometry` (`dom.rs:304`): "text-run leaves
  share their parent element's `node`" — fragments are
  keyed by the PARENT ELEMENT's pointer, never the text
  node's. `collect_fragments` (`dom.rs:242`) confirms
  fragments carry `frag.node` = element.
- CONSEQUENCE: the layout hook returns `None` for a text
  node pointer. A Range over a text node CANNOT use the
  hook on the text node. **Design decision (parent):
  a text-node range returns the PARENT ELEMENT's rect**
  (via the hook on the parent). For the driver's ONLY
  live use — `isVisibleTextNode`, which checks
  `width > 0 && height > 0` — this is correct in the
  cases that matter: visible text → parent has a box;
  `display:none` ancestor → no box → zeros. Partial
  ranges (`setStart`/`setEnd` mid-text) do NOT shrink
  the rect — document the approximation in the eval;
  exact per-text-node fragments are a named follow-up.
  The gate MUST assert behaviour (visible → non-empty,
  hidden → empty), NOT exact rect equality for text.

## §1. Scope

### Tier 1 (must — the milestone is not done without these)

1. **Globals + prototype chain.** `Element`,
   `HTMLElement`, and one `HTML*Element` constructor per
   tag, all "Illegal constructor" like `Node` (M29
   pattern: `build_*_constructor` with `.prototype` =
   the proto object, `prototype.constructor` set back).
   Chain: `Node.prototype` ← `Element.prototype` ←
   `HTMLElement.prototype` ← `HTML*Element.prototype`.
   `prototype_for` maps tag → per-tag proto (not the
   shared element proto). Every tag the HTML parser can
   emit gets a constructor; unlisted tags →
   `HTMLUnknownElement`. Tag set: `a, body, button, div,
   form, h1–h6, head, html, iframe, img, input, li,
   link, meta, ol, option, p, script, select, span,
   style, table, tbody, td, textarea, th, thead, title,
   tr, ul, frame` + `HTMLUnknownElement`. `el.constructor
   === HTMLDivElement`, `div instanceof Element /
   HTMLElement / HTMLDivElement`, `input instanceof
   HTMLInputElement`, `img instanceof HTMLImageElement`,
   `iframe instanceof HTMLIFrameElement`.
2. **Move input/textarea members** (`value`, `type`,
   `defaultValue`, `selectionStart`, `selectionEnd`,
   `select()`) from shared `element_proto` to the
   `input` / `textarea` protos. CLOSES the M38 §3
   deviation: `div.value = x` now creates an own JS
   property (Chrome behaviour), no longer swallowed.
   Existing M38 keyboard gates must stay green.
3. **`HTMLImageElement` members** on the `img` proto:
   - `src` — reflects the attribute, resolved to an
     absolute URL against the document URL (same
     resolution the resource loader uses); no `src`
     attribute → `""`.
   - `complete` — `true` when: no `src`, OR the URL is
     in the per-tab image-state map as Loaded OR Failed;
     `false` when the URL was never attempted (incl.
     `src` set after load).
   - `naturalWidth` / `naturalHeight` — intrinsic size
     from the map when Loaded, else 0.
   - Engine work: per-tab image-state map populated in
     `load_images` (both the decode-success AND the
     decode/fetch-failure outcomes — failure must be
     recorded, the cache alone cannot distinguish
     "failed" from "never attempted"), shared into the
     runtime via the layout-hook pattern.
4. **`document.createRange()` + `Range` global.**
   `new Range()` is legal; plain `Range()` throws
   `TypeError` (WebIDL — unlike `Node`/`Element`).
   Methods: `setStart`, `setEnd`, `setStartBefore`,
   `setEndBefore`, `setStartAfter`, `setEndAfter`,
   `selectNode`, `selectNodeContents`, `collapse`,
   `cloneRange`, `getBoundingClientRect`,
   `getClientRects`, `toString`. Properties: `startContainer`,
   `startOffset`, `endContainer`, `endOffset`, `collapsed`,
   `commonAncestorContainer`. Rect semantics: element
   range → layout-hook rect (no box → all zeros, Chrome
   behaviour); text-node range → PARENT element's rect
   (§0 — documented approximation); `setStart(document,
   0)` (the driver's reset call) must not throw.
   `getClientRects` returns an ARRAY of plain rect
   objects (same shape as `getBoundingClientRect`'s
   object) — no `DOMRect` exists yet.
5. **`Element.getClientRects()`** — array of plain rect
   objects: `[hook rect]` for an element with a box,
   `[]` when no box. Same geometry source as M35.
6. **`Element.shadowRoot`** getter → `null` (no shadow
   DOM exists).
7. **Flip `puppeteer-locate-nodes-bidi.mjs` step 4** to
   the real `::-p-text` assertion (delete the
   machine-check block, assert `page.$('::-p-text(Para
   One)')` returns the element). The script currently
   FAILS HARD if `typeof Element !== "undefined"` without
   the flip — that failure is the reminder, not a
   regression.

### Tier 2 (land if cheap; otherwise named follow-up)

- `Document` global (`document instanceof Document`) —
  the driver never checks it (0×); skip unless free.
- Range mutation methods (`deleteContents`,
  `extractContents`, `cloneContents`, `insertNode`,
  `surroundContents`) — only the dormant contenteditable
  path needs `deleteContents`; skip.
- `window.getSelection` / `Selection` — skip (needs
  `isContentEditable` too).
- `createTreeWalker` + `NodeFilter` — only the
  screenshot-options path calls it; skip (follow-up
  below).
- `HTMLInputElement.checked`, select `value`/`options`
  — `check()`/`selectOption` are El-decided future work,
  NOT in this chain; skip.

### Explicitly OUT of scope

- `Document` global beyond Tier 2, `DOMRect`,
  `isContentEditable`, contenteditable typing,
  `check()`/`uncheck()`, `selectOption()`,
  `setInputFiles()`, shadow DOM, sub-frames/iframes
  loading, reactive img fetch on `src` set, XPath,
  accessibility tree, `Element.checkVisibility` changes,
  layout/style changes (M11 hashes must not move).

## §2. Design notes for the builder

- Follow the M29 `Node` constructor pattern exactly
  (`build_node_constructor`, bindings.rs:3888): native
  fn → `FunctionObjectBuilder` → set `prototype` on the
  ctor object + `constructor` on the proto. One generic
  helper builds every `HTML*Element` ctor from
  (name, proto) — do NOT copy-paste 30 builders.
- Protos are built in `install_globals` (bindings.rs:5383)
  BEFORE they are moved into `__veyra_refs`; ctors hold
  the same objects as their `prototype`. Store each
  per-tag proto in `__veyra_refs` (`__html_div_element_proto`,
  …) so `prototype_for` / `wrap_node` can find them —
  same as `__element_proto` today.
- `prototype_for` (bindings.rs:872) is the ONLY place
  that decides a wrapper's proto: `NodeKind::Element(tag)`
  → tag table; `Document` → `document_proto`; else
  `node_proto`. The tag table lives in ONE place (a
  `match` on the tag name, fallback `HTMLUnknownElement`).
- The image-state hook: mirror the layout hook
  (lib.rs:1236–1244). The map is per-tab (image cache is
  per-context — the map keys are resolved URLs; the
  context is the tab's active context at load time).
  `load_images` records Failed for BOTH fetch failure
  AND decode failure (the loader's errors already carry
  both — wire them into the map, do not invent a second
  error channel).
- `Range` host state: a small struct in veyra-js
  (start/end `NodeRef` + offsets), stored like
  `EventState` (`Rc<RefCell<…>>`, wrapped via
  `wrap_event`-style helper). `commonAncestorContainer`
  = nearest common ancestor of start/end containers
  (walk `parentNode` chains — both containers are in
  the same tree for the driver's uses; if they are not,
  return the document — document it).
- `range.toString()` — the text of the selected nodes
  (`textContent` of the range; empty range → `""`).
  Keep it simple: full-node ranges only need
  `textContent` of the contained nodes.
- `src` resolution: use the same resolver the resource
  loader / `resolve_url_input` (bindings.rs:2947) uses.
  If the attribute cannot resolve (unparseable base),
  return the raw attribute — never throw from a getter.
- `getClientRects` on `Range`: for the driver's uses an
  array with the single range rect (or `[]` when empty)
  is enough; do NOT build a real fragment list.

## §3. Gates (all must be green; builder writes them)

- **Gate 0 — Rust tests.** New tests in veyra-js /
  engine-api (follow the M53 Gate 0 layout):
  `typeof Element/HTMLElement/HTMLDivElement/
  HTMLInputElement/HTMLImageElement/HTMLIFrameElement/
  HTMLFrameElement === 'function'`; `new Element()` /
  `new HTMLDivElement()` throw `Illegal constructor`;
  `instanceof` chains + `constructor` identity for
  div/input/img/iframe/unknown tag (`<custom-foo>` →
  `HTMLUnknownElement`); `div.value = 'x'` creates an
  own property (NOT swallowed — the M38 deviation
  closed); input `value`/`type`/`select()` still work;
  `document.createRange()` + Range methods (selectNode,
  selectNodeContents, setStart, collapse, cloneRange,
  toString, collapsed/start/endContainer/Offset,
  commonAncestorContainer); range rects: element →
  its box, text node → parent box, `display:none` text
  → zeros; `getClientRects` length 1 / 0;
  `shadowRoot === null`; `Range()` without `new`
  throws. Img: serve a 1×1 PNG via the test server
  (pattern in `cdp-preload.mjs:57`) — `complete ===
  true`, `naturalWidth === 1`, `naturalHeight === 1`;
  404 img → `complete === true`, natural 0; no-src img
  → `complete === true`, natural 0; `src` set after
  load via JS → `complete === false`, natural 0
  (documented limitation).
- **Gate 1 — Playwright.** NEW
  `playwright-element.mjs` (same harness as the other
  Gate 1 scripts): the `typeof`/`instanceof`/
  `constructor` checks above through the real driver;
  `page.$('text=Para One')` / `getByText` GREEN (this
  exercises `isVisibleTextNode` → `createRange` end to
  end); img `complete` + natural size on the served
  fixture; `div.value` own-property check.
- **Gate 2 — raw CDP.** NEW `cdp-element.mjs`:
  `Runtime.evaluate` checks of the same surface
  (globals, instanceof, createRange + range rects,
  getClientRects, shadowRoot, img bindings).
- **Gate 3 — Puppeteer/BiDi.** FLIP step 4 of
  `puppeteer-locate-nodes-bidi.mjs` to the real
  `::-p-text` assertion (§1.7). The rest of the script
  must stay green unmodified (M53 Tier 2 node shape,
  `script.disown`, `queryAXTree` throw).
- **Regressions (must stay green, unmodified):** Gate 1
  15 scripts, Gate 2 24 scripts, BiDi 4 scripts
  (post-M53 suite). The two NEW gate scripts join the
  suite afterwards (16 + 25).

## §4. Battery + guardrails (parent-verified baselines)

- Post-M53 baselines: **default 991, real-text 1011,
  no-default (M51 sense) 991, stub 45, paint 36, bidi
  42, devtools 106.** The builder's run must match or
  exceed these (new tests ADD to the counts; a DROP is
  a regression until proven otherwise). Stub count WILL
  move if a new file is ungated — report the
  composition, do not hide it (M53 lesson).
- **M11 hashes must not move** (style
  `0x6a9085a8656cf962`, flex-grid `0xcb0928bc735737b3`;
  geometry layout-1000 `0x4ce347036db9a169`,
  layout-10000 `0x4b8561e050956a0d`, layout-block
  `0x8c6fc9f7a14434c7`, layout-flex100
  `0xbe223f555cf2551a`, layout-grid10x10
  `0xd91d7e71817466e3`, layout-flex-in-grid
  `0x096f805fbe8b3dbc`). Run as lib tests
  `m11_style_hashes_unchanged` /
  `m11_geometry_hashes_unchanged`.
- **Fuzz 2000/2000, 0 panics** (`./target/release/veyra
  fuzz --iterations 2000 --seed 42`).
- True no-default (`-p veyra-engine-api` alone,
  `--no-fail-fast`): post-M53 baseline **70 passed /
  47 failed** — all failures pre-existing js-dependent
  tests with no `cfg` gate. New files add their own
  3/10-style split; no NEW failure class.
- Run suites SEQUENTIALLY on the idle VM (M53 orphan
  lesson: never start a second full run beside one).
- `grep -rn "m54-" crates/` must be 0 (no
  milestone-tagged test names leaking into the suite);
  no frozen script changed except the step-4 flip
  (§1.7 — the ONE established exception).

## §5. Files the builder will most likely touch

- `crates/veyra-js/src/bindings.rs` — ctors, protos,
  `prototype_for`, `value`/`type` move, img members,
  `getClientRects`, `shadowRoot`, `createRange` +
  Range (new file `crates/veyra-js/src/range.rs` if it
  grows past ~200 lines, else in bindings.rs).
- `crates/veyra-engine-api/src/lib.rs` — per-tab
  image-state map + hook at runtime build
  (lib.rs:1236 area), `load_images` records failures.
- `crates/veyra-engine-api/src/dom.rs` — only if the
  Range rect needs a helper (prefer the existing
  layout hook; do NOT touch `refresh_geometry_map`).
- `crates/veyra-devtools/tests/client/playwright-element.mjs`
  (NEW), `cdp-element.mjs` (NEW).
- `crates/veyra-bidi/tests/client/puppeteer-locate-nodes-bidi.mjs`
  — step-4 flip ONLY.
- `docs/ELEMENT_RANGE_EVALUATION.md` (NEW) — the eval
  doc, §§1–6 by the builder; parent writes §7.

## §6. Named follow-ups (NOT this milestone)

- Exact per-text-node fragment rects for Range
  (needs layout fragments keyed by text node, not
  parent element); partial-range rect shrinking.
- `Document` global, `DOMRect` (+ real
  `getClientRects` fragment lists), `createTreeWalker`
  + `NodeFilter` (screenshot-options path throws
  today), `window.getSelection` / `Selection`,
  `isContentEditable` + contenteditable typing, Range
  mutation methods, reactive img fetch on `src` set,
  `HTMLInputElement.checked` / `check()` /
  `selectOption()` (El-decided future work).
