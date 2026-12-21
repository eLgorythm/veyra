# M48 — `Element.innerText` (getter + setter) + `namespaceURI`

**Status: DONE 2026-11-10 ~03:20 WIB — parent-verified; eval
`docs/INNERTEXT_EVALUATION.md` §7. Build
not started. Authorized by El's "Lanjut" (2026-11-10 01:34 WIB)
after the M47 completion report offered innerText next.**

## §0. Audit (parent, verified from source)

### The gap

- `innerText`: **0 hits in `crates/`** — the property does not
  exist. M43 gap #2 (ranked list, `docs/REAL_SITE_PROBE.md`).
  The M43 probe checks it (`playwright-probe.mjs:120`:
  `innerTextPresent: typeof it === 'string'` — was `false`).
- Neighbours that DO exist (same prototype, same file):
  `textContent` getter/setter + `innerHTML` getter/setter,
  all defined in `build_node_proto` (`crates/veyra-js/src/
  bindings.rs:1118`; textContent at :1454, innerHTML at :1467).
  `text_content` helper is a plain recursive concatenation in
  veyra-dom (`node.rs:470`); `NodeKind::Text(String)`,
  `Node::text(value)`, `Node::element(tag)` (node.rs:191).

### Driver contract (playwright-core 1.65.0, read from
`lib/coreBundle.js` — NOT inferred)

- `Frame.innerText` / `ElementHandle.innerText` (offsets
  1382874 / 1383223) is an injected-script evaluate:
  `(injectedScript, element) => { if (element.namespaceURI !==
  "http://www.w3.org/1999/xhtml") throw
  injectedScript.createStacklessError("Node is not an
  HTMLElement"); return { result: element.innerText }; }`.
  **The real driver path therefore requires `namespaceURI` to
  exist and equal the XHTML namespace.** Veyra has NO
  `namespaceURI` getter (0 hits in `bindings.rs`) — without it,
  `locator.innerText()` throws "Node is not an HTMLElement"
  even after `innerText` itself lands. The plan includes a
  `namespaceURI` getter as D1 scope (not a separate milestone):
  `ElementData.namespace` is `Namespace::{Html, Svg, MathMl}`
  (veyra-dom `node.rs:41`, default `Html` for HTML elements) —
  map Html → `http://www.w3.org/1999/xhtml`, Svg →
  `http://www.w3.org/2000/svg`, MathMl →
  `http://www.w3.org/1998/Math/MathML`.
- Text selectors (`text=`) do NOT use innerText: they use
  Playwright's own `elementText()` fallback (offset 1160540:
  `options.useInnerText ? element.innerText :
  elementText(new Map(), element).full`). Only
  `expect.to.have.text` with `useInnerText` reads the property.
  So innerText's Playwright value is `locator.innerText()` /
  `page.innerText()` (+ the expect opt-in) — the gate must use
  the REAL `locator.innerText()` path, which also exercises
  `namespaceURI`.

### Style access (the pattern to mirror)

- `StyleHook` (`crates/veyra-js/src/runtime.rs:193`):
  `Rc<dyn Fn(&NodeRef) -> Option<Rc<ComputedStyle>>>`,
  installed by engine-api (`lib.rs:1138`, closure over the style
  snapshot). Bindings read it via
  `state.borrow().style_hook.clone()`.
- `checkVisibility` (`bindings.rs:1901`) is the exact pattern to
  copy: clone the hook, walk ancestors, read
  `computed_prop_string(style.as_deref(), "display") == "none"`,
  `visibility` hidden/collapse, opacity 0.
- `computed_prop_string(style, kebab)` (`bindings.rs:2562`):
  cascaded value via `ComputedStyle::get_str(kebab)`, else
  `PropertyId::initial_value()` for known properties, `""` for
  unknown/custom. Initials (properties.rs): display `inline`,
  visibility `visible`, white-space `normal`. All three are
  modeled `PropertyId`s (`Display`, `Visibility`,
  `WhiteSpace`).
- UA sheet (`computed.rs:91-95`): `head,title,style,script,meta,
  link { display: none; }`, `div,p,… { display: block; }`,
  `span,a,… { display: inline; }` — so script/style subtrees
  are excluded through the hook with NO layout involvement.
- `white-space` is modeled AND layout's inline splitter handles
  `pre`/`pre-line` (`veyra-layout/src/inline.rs:745`) — the
  algorithm can read it via the hook.

### Setter pattern to mirror

- `set_text_content` (`bindings.rs:972`): Document → no-op;
  clear children; one text node when non-empty; ONE merged
  childList `MutationEvent` (removed = all old children,
  added = new node; no record when nothing changes);
  `mark_mutated(state)` is called by the accessor (textContent
  setter at :1458), not inside `set_text_content` itself —
  follow whichever the accessor does.

## §1. Design

### Getter — style-aware walk, NOT a layout walk (honest
approximation, documented)

New module `crates/veyra-js/src/inner_text.rs` with a pure
function:

```rust
pub fn inner_text(node: &NodeRef, style: &dyn Fn(&NodeRef) -> Option<Rc<ComputedStyle>>) -> String
```

Pure (no Boa, no `Context`) so it is unit-testable with a stub
style closure returning canned `ComputedStyle`s. The bindings
pass a closure over the `StyleHook` (same shape as
`checkVisibility`); when NO hook is installed the getter throws
the same `TypeError` class as `checkVisibility` ("requires a
layout engine (no style hook installed)") — never a silently
wrong empty string.

Algorithm (HTML Standard "rendered text fragment",
approximated; every rule below is a NAMED case in the tests):

1. **Root not rendered → `""`.** If the target element itself
   has computed `display: none` or `visibility: hidden |
   collapse` → empty string. (Spec: the fragment of a
   non-rendered element is empty.)
2. **Walk the subtree in document order.** Skip a subtree
   entirely when an element's computed `display` is `none` or
   its `visibility` is `hidden | collapse` (covers
   `script`/`style`/`head` via the UA sheet; covers author
   `display: none` and `visibility: hidden`).
3. **Text nodes:** append the text, whitespace-handled per the
   effective `white-space` of the nearest ancestor element
   (read via the hook on the text node's parent chain — the
   parent element's computed value; `white-space` is inherited
   in the cascade, so the parent's computed value IS the
   effective one):
   - `pre` / `pre-wrap` → verbatim (no collapsing).
   - `pre-line` → collapse spaces/tabs to one space, keep
     `\n`.
   - `normal` / `nowrap` / anything else → collapse every
     run of whitespace (` `, `\t`, `\n`, `\r`) to a single
     space.
4. **Block boundaries → `\n`.** An element whose computed
   `display` is block-level (`block`, `list-item`, `table`,
   `table-row`, `table-cell`, `table-caption`, `flex`, `grid`,
   `inline-block` is INLINE for this purpose — it does NOT
   break) contributes a newline BETWEEN the text before it and
   the text after it: emit `\n` when starting a block element
   if the output is non-empty and does not already end with
   `\n`, and emit `\n` when finishing one under the same
   rule. Net effect: `<p>a</p><p>b</p>` → `"a\nb"`,
   `<div>a<div>b</div></div>` → `"a\nb"`.
5. **`<br>` → `\n`** (always appended, even consecutively:
   `<p>a</p><br><p>b</p>` → `"a\n\nb"`).
6. **`<img alt="…">` → the `alt` attribute value** as inline
   text (spec behavior; Veyra has no image rendering in the
   walk, the alt is the rendered text).
7. **`<textarea>` → its `textContent`** (default value).
   `<input>` / `<select>` → nothing (recorded gap, not in
   fixtures — Chrome returns the selected option's text for
   `<select>`; Veyra does not model form-control rendering).
8. **Finish:** strip ONE leading and ONE trailing `\n` from
   the built string (the block-boundary rule can leave them);
   do NOT collapse interior `\n\n` (rule 5 can produce them
   legitimately).

Deviations (documented, not hidden): the walk is
STYLE-based, not layout-based — it cannot see
line-breaking, floats, or `text-transform` (unmodeled in
Veyra anyway); `display: contents` is treated as inline
(no box of its own — children still walked); `visibility`
is read from the computed style, not from geometry;
`text-transform: uppercase` is NOT applied (property
unmodeled).

### Setter

Mirror `set_text_content` exactly, in `bindings.rs` next to it:
Document → no-op. Clear all children. Split the value on `\n`;
for each line create a text node (`Node::text`) and join lines
with a `<br>` element (`Node::element("br")`, appended via the
same `append_child` used by `set_text_content`). ONE merged
childList record (removed = all old children, added = the new
nodes in order; no record when nothing changes — an empty
value on an empty element records nothing). `mark_mutated`.
The setter runs BEFORE any style recompute; styles are dirty
by the existing mutation path (same as `textContent`).

### Accessors (bindings.rs, `build_node_proto`, next to
textContent/innerHTML)

- `innerText` getter + setter (element proto; on a Document
  node the getter returns the document element's innerText —
  follow what `textContent` does for Document: the
  `textContent` getter calls `text_content(&node)` for any
  node kind; the innerText getter walks from the given node
  the same way, with rule 1 applied to the node itself only
  when it is an element).
- `namespaceURI` getter (element proto; returns the mapped URI
  string for elements, `null` for Document/other kinds —
  browsers return `null` for Document nodes).

### Files

- NEW `crates/veyra-js/src/inner_text.rs` (+ `mod` wiring in
  `veyra-js/src/lib.rs`): pure `inner_text()` + unit tests.
- `crates/veyra-js/src/bindings.rs`: accessors + setter +
  `namespaceURI`.
- NEW gate scripts (see §2). NO changes to veyra-style,
  veyra-layout, veyra-dom, engine-api, or the drivers.

## §2. Gates

Post-M47 baselines: default **882**, real-text **902**,
no-default **882**, stub **9**, paint **36**, bidi **36**,
devtools **106**. M11 hashes unchanged. Fuzz 2000/2000.

- **Gate 0 — fixtures (Rust, in `inner_text.rs`):** pure-function
  tests with a stub style closure. Cases (each an exact
  string): plain text; `<p>a</p><p>b</p>` → `"a\nb"`; nested
  blocks; inline `<b>`/`<span>` (no break); `<br>` (incl.
  double-`<br>` → `"\n\n"`); `display: none` subtree (incl.
  root-hidden → `""`); `visibility: hidden` subtree + root;
  `<script>`/`<style>` excluded (via stub display none);
  `white-space: pre` verbatim (incl. `\n` + double spaces);
  `pre-line` (spaces collapse, `\n` kept); `normal`
  collapse; `<img alt="hello">` → `"hello"`; `<textarea>`
  default value; empty element → `""`; no-hook case is NOT
  unit-testable here (hook absence is a bindings concern —
  covered by a bindings-level test asserting the TypeError,
  same shape as the checkVisibility no-hook test if one
  exists, else a new one in `bindings.rs` tests).
- **Gate 1 — Playwright (NEW `crates/veyra-devtools/tests/
  client/playwright-innertext.mjs`):** fixture page served
  locally (same pattern as the other Gate 1 scripts). Use the
  REAL driver path: `locator.innerText()` (exercises
  `namespaceURI` — would throw without it), `page.innerText(
  'body')`, and a setter round-trip via
  `locator('#ed').evaluate(el => { el.innerText = 'x\ny';
  return el.innerHTML; })` (assert `<br>` present) + read-back
  `innerText` → `"x\ny"`. All expected strings exact,
  hand-computed from the §1 rules. Exit 0 iff all pass.
  Also record (not a pass/fail gate): re-run
  `playwright-probe.mjs` and confirm `innerTextPresent: true`
  on example.com.
- **Gate 2 — raw CDP (NEW `crates/veyra-devtools/tests/client/
  cdp-innertext.mjs`):** `Runtime.evaluate` exact strings for
  the same fixture cases (getter, setter, `namespaceURI`
  value `http://www.w3.org/1999/xhtml` for an HTML element,
  `null` for `document`).
- **Gate 3 — battery + regressions + fuzz:** full battery
  (deltas only for the new tests), M11 style + geometry
  hashes, `./target/release/veyra fuzz --iterations 2000
  --seed 42` → 2000/2000, 0 panics; regressions 8/8 Gate 1 +
  18/18 Gate 2 + BiDi `puppeteer-contexts-bidi.mjs` +
  early-DCL (CDP + Playwright) + preload `cdp-preload.mjs`.
  Temp instrumentation (if any) uses the `[m48-…]` prefix and
  is removed + `grep -rn "m48-" crates/` = 0 before and after
  the gates.

## §3. Delivery

- Eval doc: append M48 §§1–6 to a new `docs/
  INNERTEXT_EVALUATION.md` (same shape as the per-milestone
  evals); parent writes §7 after independent verification.
- Flip this plan to DONE after the parent's DONE decision.
- `ENGINE_DECISIONS.md` §56, `ARCHITECTURE.md` §3.51,
  `ROADMAP.md` M48 entry, `COMPATIBILITY.md` (Wikipedia row +
  Playwright row: `innerText` green), MEMORY.md + GOAL.md,
  goal entry.
- Report to El in Indonesian, measured numbers only.

## §4. Out of scope (do NOT fold in)

- `text=` selector support (Playwright's own `elementText`
  already works — nothing to build).
- `<select>` innerText, `text-transform`, layout-based
  line breaking, `display: contents` special-casing beyond
  inline treatment.
- localStorage (the NEXT milestone after this one, in the
  authorized order).
- Any change to the cascade, layout, or the drivers.
