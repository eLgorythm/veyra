# M158 — Live `HTMLCollection` / `NodeList`

Chain item 2 of 25. El ordered the whole gap list fixed after M156
(2026-12-01 00:47 WIB), chain-style, no choice per milestone. M157
(table mutation methods) made the staleness first demoable from
inside a page — `table.rows` held before `insertRow()` stays stale.
The daily research 2026-12-01 prepared this milestone (note:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-12-01-live-collections.md`).

## §0. Context

Every "collection" in Veyra today is a fresh plain JS array per
access — a snapshot, not a live view. A held reference never
follows a mutation (`const c = el.children; el.appendChild(x);
c.length` stays old), `el.children === el.children` is false
despite the `[SameObject]` getters, and `Array.isArray(coll)` is
true. There is no global `NodeList` / `HTMLCollection` and no
`.item()` / `.namedItem()`.

Baseline: M157 DONE & verified (gates 26/26 + 25/25, battery
1790/1810/1790/66, regressions 187/187, jscompat 80/0/0 both).
CDP 91 methods / 16 domains, BiDi 39 arms — M158 adds no protocol
surface.

## §1. Audit findings (parent, from the code)

All in `crates/veyra-js/src/` unless noted.

1. **`wrap_node_list` (`bindings.rs:1210-1220`)** builds a fresh
   `JsArray` from a `Vec<NodeRef>` — 20 call sites. The ones
   M158 must turn live: `childNodes` (:1907), `children` (:1920),
   `table.rows` (:3586), `tBodies` (:3609), `section.rows` (:3693),
   `row.cells` (:3727), `.labels` (:3850), `select.options`
   (:3896, via `form.rs: options_of`), `getElementsByTagName`
   / `getElementsByClassName` on Node (:4154/:4168/:4171) and on
   Document (:4745/:4759/:4762). The M154 comment (:2985-2988)
   admits the snapshot precedent explicitly.
2. **Must stay snapshots (correct per spec, do not touch):**
   `querySelectorAll` (:4200, :4791) — static by spec;
   MutationObserver records (:7103-7104) — sequences, snapshot
   is correct; `elementsFromPoint` (:5066) — the spec returns a
   `sequence<Element>`, a fresh array is correct.
3. **The reuse pattern exists — `classList` (M132).**
   `crates/veyra-js/src/class_list_bindings.rs` (1,014 lines):
   a `JsProxy` with the same six traps as the M49 storage proxy
   (`build_storage_proxy`, `bindings.rs:8687`), trap data =
   `HostState` + the element's `NodeRef`, every trap/method
   re-reads the source of truth at call time, and the proxy is
   cached per element in `__veyra_refs` (the hidden-object
   mechanism, `bindings.rs:51`, also used by XHR/WS/abort),
   keyed by the node's address. Consequence, recorded honestly
   in that module: the methods live on the per-element target
   (Boa 0.22.0 exposes no public proxy-target accessor), so
   `a.classList.add === b.classList.add` is FALSE — M158
   inherits the same deviation for `item` / `namedItem` /
   `@@iterator` unless the builder finds a shared-proto path.
4. **The filters already exist as Rust helpers** —
   `get_elements_by_tag_name`, `elements_by_classes`,
   `table_rows` (WHATWG nearest-table filter, M154),
   `section_rows`, `row_cells`, `labels_of`, `options_of`,
   element-children. Only the object is missing, not the data.
   `wrap_node` (:1149) already keeps node identity (M29), so
   `rows[0] === table.firstChild` comes free.
5. **`returnByValue` is a real check, not an assumption.**
   `runtime.rs:2880` `serialize_value` / `:2921`
   `serialize_object_value`: "Arrays and plain objects only…
   Veyra's own DOM wrappers all have other prototypes and fail
   the walk instead of serializing as a misleading `{}`." A
   collection object returned with `returnByValue` will hit
   that walk. The builder must establish what happens (no
   crash, no hang — a documented result), and the gate pins
   the observed behavior. Chrome-faithful indexed
   serialization is a follow-up if it needs new serializer
   work — do NOT fake it.
6. **`document.forms` / `images` / `links` / `scripts` /
   `anchors` / `embeds` / `plugins` do not exist at all**
   (grep for the names in `bindings.rs` is empty). They are
   NEW getters, not liveness of existing ones — out of M158
   (see §2).

## §2. Scope

**In:** global `NodeList` and `HTMLCollection` constructors
(`instanceof` works; `new NodeList()` / `new HTMLCollection()`
throw `"Illegal constructor"` like `Node`); live objects for
every §1.1 getter — `childNodes` → `NodeList`,
`children` / `table.rows` / `tBodies` / `section.rows` /
`row.cells` / `getElementsByTagName` / `getElementsByClassName`
(Node + Document) → `HTMLCollection`, `.labels` → `NodeList`,
`select.options` → live `HTMLCollection` Tier 1 (length /
item / indexed access / `namedItem`); `[SameObject]` caching
per (node, accessor) in `__veyra_refs`, following the classList
precedent (§1.3); `length`, `item(index)` (null when absent),
indexed access, supported property indices; `namedItem(name)`
on `HTMLCollection` (first element with that ID or `name`,
tree order); `NodeList` `@@iterator` (live re-read);
`HTMLCollection` NOT iterable (`[...children]` throws);
`Array.isArray(coll) === false`.

**Out:** `document.forms` / `images` / `links` / `scripts` /
`anchors` / `embeds` / `plugins` (new getters — separate
follow-up, needs El's decision as new surface, not a fix);
`HTMLOptionsCollection` extras (`options.length` setter,
`add` / `remove`, `selectedIndex`) and
`HTMLFormControlsCollection` (`form.elements`) — Tier 2;
`querySelectorAll` stays static (regression guard);
MutationObserver records stay snapshots; `elementsFromPoint`
stays a fresh array. Zero engine changes outside `veyra-js`
unless the `returnByValue` check forces a serializer touch —
if it does, that touch is its own named change in the eval,
not a silent extra.

## §3. Spec (DOM Standard §4.2.10, live text read 2026-12-01
02:15 UTC — full citations in the research note §2)

- "A *collection* is an object that represents a list of
  nodes. A collection can be either *live* or *static*.
  Unless otherwise stated, a collection must be live. If a
  collection is live, then the attributes and methods on that
  object must operate on the actual underlying data, not a
  snapshot of the data." On creation, a filter + root are
  associated; the collection "represents a view of the subtree
  rooted at the collection's root, containing only nodes that
  match the given filter", tree order.
- `NodeList` (§4.2.10.1): `length`, `item(index)` (null when
  absent), **`iterable<Node>`**, supported property indices.
- `HTMLCollection` (§4.2.10.2): `length`, `item(index)`,
  `namedItem(name)`, `LegacyUnenumerableNamedProperties`,
  supported property names = ID then `name` of each element,
  tree order. **No `iterable`.**
- `children`: "`[SameObject]` readonly attribute
  HTMLCollection children" — "return an `HTMLCollection`
  collection rooted at this matching only element children".
  `childNodes`: "`[SameObject]` readonly attribute NodeList
  childNodes" — "return a `NodeList` rooted at this matching
  only children". The same `[SameObject]` rule covers the
  other attribute getters (`table.rows`, `tBodies`,
  `section.rows`, `row.cells`, `.labels`).
- `getElementsByTagName` / `getElementsByClassName`: "When
  invoked with the same argument, … the same `HTMLCollection`
  object MAY be returned" — identity here is MAY, not MUST.
  Liveness is MUST; `[SameObject]` is MUST only for the
  attribute getters.

## §4. Gates

Two new scripts, M154/M157 naming pattern (regression globs
pick up `playwright-*.mjs` / `puppeteer-*.mjs`, so regressions
187 → 189):

- `crates/veyra-devtools/tests/client/playwright-live-collections.mjs`
  (CDP, Playwright 1.65.0)
- `crates/veyra-bidi/tests/client/puppeteer-live-collections-bidi.mjs`
  (BiDi, Puppeteer 25.19.0)

Same numbering both drivers (BiDi minus the CDP-only
returnByValue check, if the two cannot share it — record the
difference in the eval). Checks:

1. Held `children` follows mutation: `c = el.children;
   el.appendChild(x); c.length` +1, `c[c.length-1] === x`.
2. Held `table.rows` follows `insertRow()` (the M157 demo):
   `r = table.rows; table.insertRow(); r.length` +1.
3. Held `childNodes` follows `appendChild` / `removeChild`
   (length AND indexed identity: `c[0] === el.firstChild`).
4. `el.children === el.children`, `el.childNodes ===
   el.childNodes`, `table.rows === table.rows`,
   `table.tBodies === table.tBodies` (SameObject).
5. `Array.isArray(el.children) === false`,
   `Array.isArray(el.childNodes) === false`.
6. `el.children instanceof HTMLCollection`,
   `el.childNodes instanceof NodeList`,
   `table.rows instanceof HTMLCollection`,
   `el.querySelectorAll('*') instanceof NodeList`
   (static NodeList still carries the class).
7. `item(0)` / `item(length-1)` return the node;
   `item(99) === null`; `item(-1) === null`;
   `item()` (missing arg) → 0 (WebIDL `unsigned long`
   default) — pin the observed value, do not assume.
8. Indexed access: `children[0] === firstElementChild`,
   `children[99] === undefined`.
9. `namedItem`: an element with `id="saya"` is reachable as
   `coll.namedItem('saya')` AND as `coll['saya']`;
   `namedItem('tidak-ada') === null`; a `name` attribute
   also matches (form control case).
10. `[...el.childNodes]` works and follows mutation (live
    re-read on iteration); `[...el.children]` throws
    `TypeError` (HTMLCollection is not iterable).
11. `querySelectorAll` stays STATIC: `q =
    el.querySelectorAll('*'); el.appendChild(x); q.length`
    unchanged (regression guard).
12. `getElementsByTagName` liveness: held result follows
    `appendChild` of a matching element; `item()` /
    indexed access agree.
13. `getElementsByClassName` liveness, same shape as 12.
14. `.labels` liveness: held labels follow `appendChild` of
    a label for the control.
15. `section.rows` / `row.cells` / `tBodies` liveness: held
    references follow `insertRow` / `insertCell` /
    `createTBody`.
16. `select.options` liveness: held options follow
    `appendChild` of an `option` element; `options.length`
    tracks it.
17. `document.getElementsByTagName` liveness (Document
    root), same shape as 12.
18. `for...of` over `childNodes` and `table.rows`
    (rows is HTMLCollection — NOT iterable — so this check
    asserts it throws; the iterable one is `childNodes`).
19. `Object.keys(coll)` shape: indexed keys present
    (record the observed set honestly; do not over-pin —
    `LegacyUnenumerableNamedProperties` means named
    properties are NOT enumerable).
20. (CDP only) `returnByValue`: `page.evaluate(() =>
    document.body.children, ...)` with returnByValue —
    record the observed result exactly (no crash, no hang);
    if the serializer walk returns `None`, the gate pins
    THAT as the documented M158 behavior and the
    Chrome-faithful shape becomes a follow-up.

Negative control: run both gates against the preserved M157
parent binary (`~/workspace/m157-logs-v/veyra-m157-debug`,
`934d9147…`) — expect **0/N** on both drivers: no
`NodeList` / `HTMLCollection` globals, `item` undefined,
`Array.isArray` true. Gate scripts must not use
`nextElementSibling` (the M133 gap); use `var`, not `const`,
across `evaluate_js` steps in the same realm; every evaluate
must be total (the M157 §4.1 lesson).

## §5. Unit tests (`veyra-js --lib`, new module)

New module `collection_bindings.rs` (following the
`class_list_bindings.rs` pattern) with its own test module, or
`bindings.rs` if the builder can justify it — the module
boundary is the builder's call, recorded in the eval. At
least these:

- `held_children_follow_append` / `held_rows_follow_insert_row`
- `same_object_identity` (children / childNodes / rows)
- `item_out_of_range_is_null`
- `named_item_by_id_then_name`
- `nodelist_iterable_htmlcollection_not`
- `query_selector_all_stays_static`
- `get_elements_by_tag_name_live`
- `options_follow_append`

## §6. Parent verification (what the parent will run)

Own `cargo build --offline` (debug + release) — shas must
reproduce the builder's exactly, binaries preserved in
`m158-logs/` + `m158-logs-v/` (the every-boundary rule). Own
gate runs on the restored binary; own negctl vs the M157
binary. Battery (`run-battery.sh --no-fail-fast`, expect
default/nodefault 1790 + N new unit tests, realtext + N,
stub 66, TND 103/47, fuzz 2000/2000, M11 ✓✓).
Regressions 189/189, raw 16/16, Gate 3 23/23, probes 11/11
both + old 3/3, jscompat 80/0/0 both + 6/6,
`veyra-js --lib` 258 + N. Then §7 in
`docs/LIVE_COLLECTIONS_EVALUATION.md` → wrap-up (ED §165,
ARCH §3.161, ROADMAP, COMPATIBILITY "Since M158",
MEMORY.md, goal entry) → M158 DONE report → M159
(meter/progress/output value IDL) starts immediately,
chain-style.

## §7. Risks / known deviations

- Per-element target methods (the M132 precedent): unless
  the builder finds a shared-proto path in Boa 0.22.0,
  `a.rows.item === b.rows.item` is FALSE. Accept, pin in the
  gate (identity holds per object, not across objects).
- `select.options` is a live `HTMLCollection` Tier 1, NOT
  an `HTMLOptionsCollection` — `options.length` setter /
  `add` / `remove` / `selectedIndex` stay Tier 2. The gate
  must NOT assert them.
- `getElementsByTagName` identity is MAY — the builder may
  cache or not; the gate pins liveness only, never identity
  for method calls.
- `returnByValue` (§1.5): pin the observed behavior; a
  crash or hang is a failure, a documented non-crash result
  is acceptable for M158.
- The SameObject cache must be per (node, accessor), not
  per node — `el.children` and `el.childNodes` are different
  objects, and `table.rows` differs from `table.tBodies`.
  A cache keyed by node alone would be a spec violation the
  gate would catch (check 4 covers it).
- `namedItem` name matching: ID first, then `name`, tree
  order — and the supported property names feed `coll[name]`
  access. An element with BOTH id and name answers under
  both.
