# Shadow DOM Tier 1 Evaluation (M180, chain item 23b)

## §1 Background

Item 23 split 2026-12-09: 23a iframe Tier 1 (M179, DONE),
23b shadow DOM Tier 1 (this milestone, pre-picked by El
2026-12-09 15:54 WIB). Audit: no `attachShadow`,
`Element.shadowRoot` always `null` (M54 stub), no
`composedPath`, matrix NOT_IMPLEMENTED. Plan: `docs/M180_PLAN.md`.

## §2 Scope

attachShadow open/closed, shadowRoot identity/null, encapsulated
subtree queries both ways, getRootNode composed, event
retargeting + composedPath Tier 1, slots Tier 1
(assignedNodes/Elements, named, fallback), selector piercing
open roots per driver. Out: CSS scoping/:host/::slotted,
adoptedStyleSheets, delegatesFocus, custom elements registry,
closed-root piercing.

## §3 Implementation

- `veyra-dom`: `NodeKind::DocumentFragment` +
  `NodeKind::ShadowRoot { mode, host: Weak }` (nodeType 11,
  `#document-fragment`); host owns the root
  (`Node::shadow_root: Option<NodeRef>`), root's `parent`
  stays `None` — encapsulation by construction (light
  traversal never descends in, shadow traversal never
  escapes). `composed_parent` / `root_of(composed)` cross
  the boundary explicitly; cycle + depth checks are
  shadow-including (host into its own shadow tree =
  HierarchyRequest). Fragment children move on
  append/insert; a shadow root cannot be inserted
  (InvalidNodeType); host clone never carries the shadow
  root; shadow-root clone = plain fragment. Slot assignment
  (`assigned_slot` / `assigned_nodes`, first-slot-of-name
  wins, flatten → fallback) and declarative shadow DOM
  (`attach_declarative_shadow_roots` post-parse transform,
  called from `parse_document`, fragment parse for nested
  hosts, and the `innerHTML` setter for a top-level
  template) live in `node.rs`. Event path
  (`propagation_path(target, composed)`) is flattened-tree
  aware: slotted light children continue through their slot;
  non-composed events stop at their own tree's shadow root;
  a slotted node's event still crosses to the host.
- `veyra-js/shadow_bindings.rs` (cfg `js`):
  `Element.attachShadow` (WebIDL-ish init validation:
  non-object / bad mode → TypeError; invalid host or second
  attach → `NotSupportedError` DOMException; valid-host list
  per spec + custom-element names), real `shadowRoot`
  getter (open → identity-stable root, closed → null),
  `DocumentFragment` proto + constructible ctor +
  `document.createDocumentFragment`, `ShadowRoot` proto
  chaining DocumentFragment → Node (`host`, `mode`,
  `activeElement`, `delegatesFocus`/`slotAssignment`
  read-only adjudicated), fragment queries
  (querySelector(All)/getElementById), `HTMLSlotElement`
  (new table entry; `name` reflect, `assignedNodes`/
  `assignedElements`), `Node.assignedSlot`.
- `bindings.rs`: `prototype_for` fragment/shadow arms,
  nodeType/nodeName 11, `innerHTML` setter parses shadow
  roots in host context / fragments in `div` context,
  `getRootNode({composed})`, shadow-including `isConnected`
  + `contains`, event `target` retargeting against
  currentTarget's root (window/after-dispatch = fully
  retargeted), `Event.composed` getter +
  `Event.composedPath()` (closed-tree entries hidden from
  outside listeners; empty outside dispatch).
- `events.rs`: path recorded for composedPath; window
  capture/bubble suppressed when the path is truncated at a
  shadow root (non-composed inside shadow); fresh UI events
  (`dispatch_js_event`: click/focus/input/change/…) are
  composed per spec. Mouse events were already composed.
- Automation surfaces: CDP `DOM.Node.shadowRoots` on hosts
  + `shadowRootType` on roots (whenever children are
  reported); BiDi NodeProperties `shadowRoot` remote value +
  `mode` on roots; CDP/BiDi connectedness is
  shadow-including. Selector piercing works through the
  drivers' own injected engines reading the real
  `shadowRoot` (gate checks 11–12 both drivers).
- Matrix: Shadow DOM NOT_IMPLEMENTED → PARTIAL Tier 1 in
  BOTH md + JSON (VERIFIED stays 92).

## §4 Gate

Twin scripts, loopback fixture, continue-on-failure recorder
(M179 §7 A1): `playwright-shadow.mjs` (CDP) +
`puppeteer-shadow-bidi.mjs` (BiDi), 13 discriminating +
nd1/nd2 nondiscriminating = 15. Checks: attach open
identity/host/mode/instanceof; closed null + root returned;
encapsulation both ways; getRootNode composed;
retargeting; non-composed stops; composedPath open-full vs
closed-hidden; slot assignment + fallback; attach errors;
declarative shadow DOM; selector piercing; pierced
dispatch retargets; transport tail (CDP
`DOM.getDocument` shadowRoots / BiDi ParentNode surface).
Negctl vs M179 binary: nd1/nd2 pass, all 13 discriminating
fail, both drivers.

## §5 Verification numbers

Builder 11-phase driver (`~/workspace/m180-logs/`), all
phases DONE, tally `builder-verification-tally.txt`:

- Build: touch-forced debug+release reproduce saved shas
  exactly (debug `750a6362…`, release `9612f976…`).
- Gate: 15/15 both drivers, failures [].
- Negctl vs M179 binary: passed 2, all 13 discriminating
  fail, both drivers.
- Gates-prev: M153 44, M163 13, M164 12+2, M165 10, M166 14,
  M167 14, M168 17, M169 17, M170 28, M171 18, M172 18,
  M173 15+3, cors-fetch 32, M120 worker ×3, M174 15+15,
  M128 7+7, M175 20+20, M176 12+12, M177 17+17,
  M178 12+12, M179 iframe 16+16 — all green.
- Battery: default 1954/0, realtext 1973 + 1 known flake
  (`microbenchmark_split_sane`, isolated re-run green),
  nodefault 1954/0, stub 83/0, TND 104/47 with failed set
  exactly equal to the canonical 47, fuzz 2000/0 panics,
  M11 style+geometry hashes unchanged. (+8 vs M179: dom
  lib 3, shadow_dom integration 4, bidi_locate 1.)
- Regressions 254/254, raw 17/17, Gate 3 23/23,
  jscompat 80/0/0 + 80/0/0 + 6/6.
- Lib: veyra-js 371/371, workspace --lib 1018/0.
- Matrix 201 rows, VERIFIED 92; CDP 92 methods / 16
  domains.

## §6 Deviations and adjudications

- No shadow layout/paint composition: shadow content has
  no layout box (light DOM lays out as before, assigned
  nodes paint in light position). Real input click on a
  shadow button therefore cannot land (Playwright
  visibility never passes — observed); gate check 12 pins
  retargeting via pierced `dispatchEvent`/`el.click()`
  instead. Shadow layout flattening = Tier 2 follow-up.
- No CSS scoping / `:host` / `::slotted` styling, no
  adoptedStyleSheets/constructable stylesheets (plan OUT).
  Shadow `<style>` content is inert text.
- `delegatesFocus` init accepted, behavior not implemented;
  getter reads `false`. `slotAssignment: "manual"` accepted,
  assignment stays named; getter reads `"named"`.
  `clonable`/`serializable` accepted, ignored.
- No `slotchange` event (plan: adjudicate if not free —
  mutation hooks across append/remove/setAttribute were not
  free). `assignedNodes` is live-correct on read.
- Declarative shadow DOM is a post-parse transform, not
  parser-integrated: `shadowrootdelegatesfocus` ignored;
  a template whose host already has a shadow root (or is
  not a valid host) stays a plain template element.
- CDP `shadowRoots` reported whenever children are
  (depth != 0), regardless of `pierce`; closed roots
  included (DevTools behavior). BiDi `shadowRoot` likewise
  includes closed roots.
- `ShadowRoot.activeElement` returns the focused element
  only when it lives in that tree, else null;
  `document.activeElement` is NOT retargeted to the host
  (follow-up).
- `relatedTarget` retargeting not implemented.
- Event path for fallback content and nested shadow trees
  follows the flattened tree; `eventPhase` surface
  unchanged (pre-existing).
- `innerHTML` on a plain DocumentFragment parses in a
  `div` context; on a shadow root in the host's context.
- Custom elements registry itself remains a separate item;
  hyphenated tags may host shadow roots regardless.

## §7 Parent verdict

PASS (parent, 2026-12-09). Independent verification in
`~/workspace/m180-logs-v/`: touch-forced rebuilds reproduced the
builder binaries exactly (debug `750a6362…`, release
`9612f976…`); gate 15/15 both drivers; negctl vs M179 binary
2/15 both drivers — all 13 discriminating checks fail, the
continue-on-failure gate closes M179 §7 A1; gates-prev all green
incl. M179 iframe 16/16 both; battery 1954/1974/1954/83 (builder
realtext 1973 + known `microbenchmark_split_sane` flake, isolated
rerun green; parent realtext clean), TND 104/47 set-identical,
fuzz 2000/2000, M11 hashes intact; regressions 254/254, raw
17/17, Gate 3 23/23, jscompat 80/0/0 + 80/0/0 + 6/6, lib
371/371 + 1018/0, matrix 201/92 (Shadow DOM NOT_IMPLEMENTED →
PARTIAL Tier 1), CDP 92/16. §6 adjudications accepted: no shadow
layout/paint composition (real input click cannot land — gate
pins retargeting via dispatch), no CSS scoping/:host/::slotted,
no adoptedStyleSheets/slotchange/delegatesFocus behavior, DSD
post-parse, CDP shadowRoots incl. closed at depth≠0,
activeElement/relatedTarget not retargeted. Follow-ups: shadow
layout/paint Tier 2, CSS scoping, slotchange.
