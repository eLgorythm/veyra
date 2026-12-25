# M242 Evaluation — interface registry + instanceof chains (1a)

Plan: `docs/M242_PLAN.md`. Baseline M241 (`410fb58`):
battery 2157/0, regression effective 432/434 (2 external
modern-probe timeouts), TND 104/47, gate READY. Scope =
tier-1 #3 + the getComputedStyle half of #8 from
`docs/API_GAP_AUDIT_M240.md`, gassed by El 2026-12-25
("Gas M242 1a registry/instanceof pakai draf plan itu").
Basis: Guin's constructor/instanceof/DOMParser research,
independently verified (`research_notes/
verifikasi-constructor-instanceof-domparser-guin-2026-12-25.md`
in the workspace root, outside the repo). Binding framing
from that verification: the registry is a proven design
choice, not a spec mandate — the spec mandates the
observable WebIDL behavior; the `CSSStyleProperties`
toStringTag follows the current ED but is not the material
gate (`instanceof CSSStyleDeclaration` is); already-correct
behavior must not regress (HTML*Element instanceof incl.
Puppeteer Locator's HTMLInputElement, illegal
Node/Element/HTMLElement, constructible EventTarget,
NodeList/HTMLCollection/DOMStringMap/Range/Selection
chains, `el.style instanceof CSSStyleDeclaration`, wrapper
identity, toStringTag sweep).

## 1. Baseline / what was wrong (audit M240 + probe)

- No central interface table: constructors were ad hoc
  (`build_abstract_constructor`, `HTML_ELEMENT_TABLE`, refs
  map, toStringTag sweep). Interface-object parent chains
  were missing (`Object.getPrototypeOf(Node)` was not
  `EventTarget`), `ctor.prototype` descriptors were
  writable/configurable in places, global interface
  descriptors inconsistent.
- `element instanceof EventTarget` false (Node proto
  parented to Object.prototype); no CharacterData/Text/
  Comment/Attr/DocumentType/HTMLDocument globals at all;
  `new Text/Comment/Document` impossible; main document
  tagged HTMLDocument by a sweep special case while
  `new Document()` was illegal.
- No IDB* globals except a plain-object `IDBKeyRange`
  (`typeof IDBKeyRange === "object"`, no `includes`);
  request/database/transaction protos parented to
  Object.prototype despite EventTarget in the IDL;
  versionchange events were plain Events.
- `getComputedStyle` returned a plain snapshot object:
  `instanceof CSSStyleDeclaration` false (the one
  correct→wrong regression in audit M240), not live, no
  CSSStyleProperties.
- `el.attributes` was a snapshot plain object;
  `getNamedItem` did not return a real Attr;
  `classList instanceof DOMTokenList` had no global to
  check against.
- Worker realm had no EventTarget global and no registry
  wiring over the globals it does expose.

## 2. Scope

A) Central declarative per-realm interface registry
(name → parent → constructibility) driving interface +
prototype objects, both parent chains, `prototype`
descriptor (writable:false, enumerable:false,
configurable:false), `@@toStringTag`,
`prototype.constructor`; existing ad hoc foundations
migrated, not greenfield. Worker realm only as far as its
globals go.
B) Chains EventTarget ← Node ← Element / CharacterData /
DocumentFragment / Attr / DocumentType; CharacterData ←
Text/Comment (constructible); ShadowRoot ←
DocumentFragment; HTMLDocument ← Document;
CSSStyleProperties ← CSSStyleDeclaration; Document /
DocumentFragment / EventTarget constructible; the rest
illegal exactly per the verification table; HTML*Element
stays [HTMLConstructor] (calls throw without
customElements).
C) IDB* illegal globals, IDBKeyRange statics over the
real implementation + `includes`,
IDBVersionChangeEvent constructible.
D) Live-surface instanceof: getComputedStyle live
readonly CSSStyleProperties, classList DOMTokenList,
attributes NamedNodeMap live with real Attr.
E) Receiver brand checks on touched paths (fake `this`
throws TypeError).
Out of scope (unchanged, still absent honestly):
DOMParser (1b, parked), BiDi remainder, customElements,
streams, remaining Document/Element audit batches except
where the chains touched them.

## 3. Implementation

- `interface_registry.rs` (new): `INTERFACES` table
  (name/parent/constructibility for the core, CSSOM, IDB
  and Event families; HTML*Element parents derived),
  `wire_interface` (prototype descriptor + constructor +
  tag + interface-object parent), `build_illegal_constructor`
  (both `new X()` and `X()` throw TypeError "Illegal
  constructor"), `define_interface_global`
  (writable/enumerable:false/configurable), and
  `wire_interface_chains`, the end-of-install sweep that
  finishes constructor chains + descriptors for whatever
  registry/HTML*Element globals the realm actually has —
  so the same code serves window and worker realms.
  Unit tests: parent chains terminate, constructibility
  table, IDL parent relationships.
  `build_abstract_constructor` now delegates to the
  registry, so every existing caller gained the wiring.
- `navigator_window_bindings.rs`: Node proto chains to
  EventTarget proto (fixes `element instanceof
  EventTarget`); EventTarget ctor wired through the
  registry; `EventTarget.prototype.add/remove/
  dispatchEvent` delegate by receiver brand — plain
  targets use plain-target storage, Node receivers use
  the real node listener storage, window uses its own
  methods, fake receivers throw TypeError.
- `bindings.rs`: CharacterData/Text/Comment/Attr/
  DocumentType/HTMLDocument protos + globals;
  constructible `new Text(data?)`, `new Comment(data?)`
  (plain calls throw, omitted data = ""), `new Document()`
  (empty plain Document, not HTMLDocument); DocumentType
  name/publicId/systemId/internalSubset; toStringTag
  sweep extended and the Document→HTMLDocument special
  case removed (the tag now comes from the chain);
  `CharacterData.data` getter/setter fixed to cover
  Comment (was Text-only — exposed by constructible
  Comment); `getComputedStyle` returns a live readonly
  CSSStyleProperties object (camelCase accessors resolve
  through the style hook per read, indexed names,
  length/cssText/getPropertyValue/item live,
  setProperty/removeProperty readonly no-ops, fake
  receiver TypeError); `Element.attributes` returns the
  live NamedNodeMap.
- `veyra-dom/node.rs`: `Node.html_document` flag;
  `Node::document()` is the HTMLDocument (parser/main),
  `Node::plain_document()` for `new Document()` and XHR
  response documents (`xhr_bindings.rs`).
- `attr_bindings.rs` (new): real Attr wrappers (identity
  cached per element+name, live value/nodeValue/
  textContent get/set with MutationObserver attribute
  records, ownerElement, detached keeps last value) and
  the live NamedNodeMap proxy (identity-stable per
  element, live length/index/named access, item/
  getNamedItem(NS)/setNamedItem(NS)/removeNamedItem(NS)
  with InUseAttributeError/NotFoundError, mutation
  records). DOMTokenList/NamedNodeMap illegal globals
  over the live protos; `class_list_bindings.rs` exposes
  the shared token-list proto.
- `cssom_bindings.rs`: CSSStyleProperties proto ←
  CSSStyleDeclaration proto + illegal global;
  declaration proto roots parent to Object.prototype.
- `indexed_db_bindings.rs`: request/database/transaction
  protos ← EventTarget, IDBOpenDBRequest ← IDBRequest
  (open/delete requests), IDBCursorWithValue ← IDBCursor
  (openCursor vs openKeyCursor; `IDBObjectStore.
  openKeyCursor` added — it existed only on IDBIndex),
  IDBFactory proto under the factory instance; illegal
  globals for all IDB* interfaces; IDBKeyRange rebuilt
  as a real illegal-constructor function carrying
  only/lowerBound/upperBound/bound statics +
  `prototype.includes` with brand check;
  IDBVersionChangeEvent constructible (oldVersion 0 /
  newVersion null defaults, EventInit honored) and
  dispatched versionchange/upgradeneeded events are
  instances of it.
- `worker_bindings.rs`: EventTarget installed in the
  worker scope; registry sweep at end of worker install
  (DOM/IDB globals stay absent there — only as far as
  the realm's globals go).

## 4. Gate

New: `playwright-m242-registry.mjs` (CDP) +
`puppeteer-m242-registry-bidi.mjs` (BiDi), 8 checks each:
(1) EventTarget/Node/Element/HTMLElement/Document/
fragment/shadow chains + constructor-object and
prototype parent chains; (2) CharacterData/Text/Comment/
DocumentType constructible-vs-illegal table; (3)
Document/DocumentFragment/EventTarget constructible,
illegal batch, plain-call TypeErrors; (4) getComputedStyle
instanceof + live + readonly + surface; (5) classList
DOMTokenList, attributes NamedNodeMap live, real Attr
identity/owner/value-set/remove/reattach/InUse/NotFound;
(6) prototype/global descriptors, prototype.constructor,
names, tags; (7) brand checks (fake EventTarget/Node/
computed-style/Attr/IDBKeyRange receivers TypeError,
EventTarget method delegated onto an element really
registers) + HTMLInputElement regression; (8) IDB
illegal globals, factory/request/db/tx/store/index/
cursor/key-cursor instanceof over a real open/upgrade,
KeyRange statics+includes, VersionChangeEvent ctor +
dispatched upgrade event instanceof, worker realm
(EventTarget constructible + dispatch, Event descriptor,
Node absent, CustomEvent instanceof Event).
Result: **8/8 CDP, 8/8 BiDi**. Negative control against
the M241 binary (`veyra-m241-negctl`, sha `a9534dd1…`):
**0/8 both paths**.

Gate-found bugs fixed during the milestone (not waived):
`Comment.data` read empty (CharacterData.data was
Text-only), `IDBObjectStore.openKeyCursor` absent.
Regression-found: the M235 Event subclasses were not in
the registry table, so `MouseEvent.BUBBLING_PHASE` did
not inherit (CustomEvent did); the whole Event family is
now table rows and the sweep wires their constructor
chains.

## 5. Suites

Full chain in `~/workspace/m242-logs/` (the first driver
died in a VM restart during battery nodefault compile;
realtext was green and not rerun, the resume driver ran
default-rerun + nodefault onward — see
`tally-progress.txt`).

- Battery: default first pass **2157/3** — the 3 failures
  were stale Rust pins this milestone intentionally
  obsoleted (`document.constructor === Document`,
  `new Document()` illegal, text-node proto ===
  Node.prototype; all three updated to the spec behavior
  mid-battery), rerun **2160/0**; realtext **2182/0**,
  nodefault **2160/0**, stub **89/0** (all exit 0);
  true-nodefault **104/47**, exit 101 expected, failed set
  identical to the canonical 47 except the known M227
  rename (`tab_traverses_focus`); fuzz 2000/0 panics;
  M11 style + geometry hash tests pass (hashes unmoved).
  +3 tests vs M241 (2157 → 2160, the registry unit tests).
- Binary shas stable pre/post battery: debug
  `379791cc…`, release `989db897…`. Gate final on the
  rebuilt binaries: **8/8 CDP, 8/8 BiDi**; negctl vs M241
  **0/8 both paths**. (The Event-family registry rows
  added after regressions moved the debug sha to
  `22cf7156…`; gate rerun on that binary **8/8 + 8/8**,
  registry unit tests 3/3.)
- Regressions: **425/436** first pass (436 = 434 + the two
  new M242 gate scripts). The 11 failures: 8 stale-pin
  scripts pinning pre-M242 behavior (text/comment/doctype
  `[object Node]`, phase constants absent on subclass
  constructors, `document.constructor === Document`,
  `new Document()` illegal, text-node proto ===
  Node.prototype — deviation-pins, event-deviation-pins
  ×2, selection ×3, small-batch-rerun8, cdp-node-global;
  pins updated to the spec behavior, isolated reruns all
  green), modern-probe ×2 (900 s timeout at Wikipedia,
  the last site, 29 site results recorded — known
  external class), puppeteer-first-use-bidi (known-fast
  median over the 50 ms threshold; see below).
  Effective **433/436**.
- first-use isolation, back-to-back on this machine:
  M241 negctl binary median 49.2–51.4 ms, M242 binary
  52.3–55.8 ms across repeated isolated runs. The sweep
  itself is not the cost (env-disabled sweep measured the
  same); the ~3–5 ms is the added interface-object
  install surface (~19 new globals/protos) in a debug
  build, against a threshold the M241 binary already
  straddled. Not waived — reported as-is for the parent
  verdict.
- Raw **17/17**, Gate3 **23/23**, jscompat **149 + 149 +
  6**, all exit 0.

## 6. Remainders / deviations (honest)

- Attr is a JS-side wrapper, not a veyra-dom node kind:
  `Node.prototype` methods called on an Attr throw
  TypeError (brand downcast); the Attr proto carries the
  Node-shaped accessors scripts commonly read
  (nodeType/nodeName/parentNode/ownerDocument/childNodes).
  Remove-then-re-add reuses the cached Attr identity
  (spec mints a new Attr per attribute creation).
- NamedNodeMap/classList methods are own closures on the
  proxy target and ignore the receiver (pre-existing
  pattern); extracted unbound methods still work instead
  of throwing. Accessor brand checks on touched paths
  (Attr value, computed style, IDBKeyRange.includes,
  EventTarget methods) do throw.
- `IDBCursor.value` accessor lives on the base cursor
  proto (reads undefined for key cursors); spec places it
  on IDBCursorWithValue.
- DocumentType.internalSubset always "" (parser records
  none). `new Document()` has no documentElement until
  one is appended (spec-shaped empty document).
- getComputedStyle with a pseudo-element argument still
  returns an empty declaration; computed values serialize
  colors as `#rrggbb` (pre-existing hook format).
- Registry covers the interfaces this milestone touched
  plus Event/CSSOM/collections; interfaces outside the
  table (e.g. Range, MutationObserver) keep their ad hoc
  wiring until a later migration — their observable
  behavior was not regressed (gate + regressions).
- Worker realm: EventTarget/Event family wired; DOM and
  IDB globals remain absent in workers (not added merely
  for registry completeness).

## 7. Parent verdict

DONE, parent-verified 2026-12-25, accepted by El with the
known-fast remainder recorded. Parent recount matches builder
tally: battery 2160/2182/2160/89, TND 104/47 canonical except
M227 rename, fuzz 2000/0, M11 unmoved, tree binary debug
22cf7156. Parent re-ran both gates: 8/8 CDP + 8/8 BiDi;
negctl M241 0/8 both paths. Regressions effective 433/436:
8 stale-pin scripts updated to spec behavior and green on
isolated rerun, 2 modern-probe external timeouts at Wikipedia,
1 puppeteer-first-use-bidi known-fast median 53.6 ms vs 50 ms
threshold (parent rerun 53.2-55.8, consistent; builder
isolation: sweep off measures the same, cost is ~3-5 ms
installing ~19 new interfaces per realm in debug build, M241
already 49-51 ms). El's decision 2026-12-25 21:06 WIB: accept
DONE, do NOT move the threshold pin, record realm-install
optimization as an explicit follow-up candidate. Raw 17/17,
Gate3 23/23, jscompat 149+149+6. Remainders in §6 accepted;
DOMParser 1b and remaining BiDi surface are next candidates,
awaiting El's Gas.
