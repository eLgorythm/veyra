# M251 Evaluation — customElements (autonomous Tier 1)

Plan: `docs/M251_PLAN.md` (gassed El 2026-12-27 02:18 WIB).
Baseline M250 `1ef931b` (public `fbde27e`), dispatch
62/69 + 24/24, audit 905/280/18. Logs:
`~/workspace/m251-logs/`. Audit tier-1 queue item 2.
Shadow DOM Tier 1 already exists (M180) — the plan's
"shadow absent" premise was stale; custom elements can
attachShadow in their constructor (gate-proven).

## 1. What was built

- **Registry** (`crates/veyra-js/src/custom_elements.rs`,
  per-realm `CeState` in `HostState`): `window.customElements`
  (`CustomElementRegistry` registry interface, illegal
  constructor) with define/get/getName/whenDefined/upgrade.
  Name validation per spec (lowercase start, hyphen,
  reserved names excluded; simplified PCENChar set
  `[a-z0-9._-]` recorded), duplicate name/constructor →
  `NotSupportedError`, invalid name → `SyntaxError`
  DOMException, constructor must extend `HTMLElement`
  directly or another registered custom element (prototype
  chain + constructor-parent checks), `observedAttributes`
  read once at define.
- **Construction** via the M242 `[HTMLConstructor]` seam:
  `HTMLElement`'s native constructor returns the element
  being constructed on `super()` during host-driven
  construction (createElement/createElementNS/upgrade),
  else `TypeError("Illegal constructor")`. Boa exposes no
  `new.target` to native functions, so a direct `new X()`
  after define throws that TypeError — recorded remainder.
  Constructor exceptions mark the element failed (spec
  failed-custom-element state; no lifecycle), never
  propagate out of createElement/upgrade.
- **Lifecycle**: connected/disconnected (insert/remove/
  move/subtree, tree order), attributeChanged with
  observedAttributes, adoptedCallback on adoptNode.
  DOM insert/remove primitives report through a new
  `veyra_dom::reactions` thread-local sink (live_range
  pattern), installed by the native-call wrapper around
  each native call once a definition exists; reactions
  drain synchronously after the causing native call, FIFO.
  Events carry connectedness at emit time (fragment-parse
  inserts must not connect). attributeChanged is
  diff-driven (observed-attribute snapshots compared after
  each native call), covering setAttribute, reflected
  setters, dataset (proxy traps drain explicitly), and
  parser-set attributes uniformly. Callback exceptions are
  swallowed (spec report-the-exception has no reaction
  reporting path yet — recorded).
- **Upgrade**: parser-created elements upgrade on define
  (document tree walk; cached wrappers re-prototyped),
  insertion upgrades candidates (innerHTML included),
  `customElements.upgrade(root)` manual. Reaction order
  per element: constructor, attributeChanged (initial
  observed attributes), connected.
- **`:defined`** pseudo-class: selector parse + style
  matching via `veyra_dom::reactions` defined-state keyed
  by document root + upgraded node set; style-sharing key
  bit 32. Computed style proven in gate.
- **Honest scope**: customized built-ins (`extends`) →
  `NotSupportedError`; `formAssociated` →
  `NotSupportedError` (form-associated out of scope);
  `attachInternals`/`ElementInternals` stay absent;
  worker realm has no registry (absent, not faked).

## 2. Gate

8 checks + realm isolation, CDP (Playwright) and BiDi
(Puppeteer) twins, both 9/9: define/createElement/
registry, parser upgrade + `:defined` computed,
lifecycle order move/subtree/remove, attributeChanged
observed-only (incl. dataset), whenDefined
(before/after/invalid-reject), validation errors,
upgrade()/innerHTML/adopted, subclass + shadow + old
surface, second-page registry isolation. Negctl M250
binary: 0/9 (customElements undefined, `:defined`
unknown pseudo-class). M242–M250 gates in chain.

## 3. Stale pins updated (intentional behavior change)

- M246/M248 gate twins pinned `typeof customElements ===
  'undefined'` → now `'object'` (4 files). Rerun after
  chain; regression markers for those scripts refreshed.

## 4. Suites

Chain `~/workspace/m251-logs/run-all-m251.sh`, sequential,
drivers copied from M250 with every `L=` updated first
(diff-verified). Battery: default as-run 2165/1 (the one
failure is the interface-registry unit test pinning
HTMLElement illegal — updated to HtmlConstructor mid-chain;
nodefault phase compiled after the fix and isolated rerun
both green, so effective **2166/0**), realtext as-run
2187/1 (`measurer_counters_add_up` timing flake, isolated
rerun green → effective 2188/0), nodefault 2166/0, stub
89/0, TND **104/47** exit 101 (canonical set), fuzz
2000/0, M11 hashes unmoved. Binary debug `52782b0d`,
release `9f738158`, shas stable pre/post battery.
Regressions as-run **446/448** (2 modern-probe external
timeouts, the known pattern; +2 new M251 gate scripts in
the total). Raw 17/17, Gate3 23/23, jscompat 149/149/6.
Known-fast median **26.9 ms** (runs 25.6–29.3), under the
unmoved 50 ms pin.

## 5. Honest remainders

- Direct `new X()` throws (no `new.target` in Boa).
- Customized built-ins, form-associated, ElementInternals
  absent/explicit-error as above.
- Parser-inserted elements after define (streaming parse
  outside JS) upgrade on first JS-visible insertion or
  manual upgrade, not at parse time.
- Mutations bypassing the central DOM primitives and the
  native-call wrapper (direct children manipulation,
  some proxy traps other than dataset) can delay
  reactions until the next native call.
- Callback exceptions swallowed, not reported.
- `whenDefined` name validation uses the simplified
  PCENChar set; non-ASCII names rejected.
- Upgraded-element registry holds NodeRefs for the realm
  lifetime (wrapper-cache class retention).

## 6. Docs

README milestone row, COMPATIBILITY "Since M251",
ROADMAP entry updated with measured counts.

## 7. Parent verdict

Parent-verified 2026-12-27. Gate CDP 9/9 parent rerun,
BiDi twin 9/9, negctl M250 0/9, M242-M250 gates green;
battery effective 2166/0 (default as-run pin fixed
mid-chain, nodefault + isolated green), realtext
effective 2188/0, nodefault 2166/0, stub 89/0, TND
104/47 canonical, fuzz 2000/0, M11 unmoved; regressions
446/448 as-run (2 modern-probe external timeouts), raw
17/17, Gate3 23/23, jscompat 149/149/6; known-fast
26.9 ms under unmoved 50 ms pin; debug 52782b0d.
Plan premise corrected: shadow DOM Tier 1 exists since
M180. Verdict: DONE.
