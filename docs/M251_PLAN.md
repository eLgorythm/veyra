# M251 Plan — customElements (autonomous custom elements Tier 1)

Gassed by El 2026-12-27 02:18 WIB. Gate READY. Baseline
M250 local 1ef931b, public fbde27e, dispatch 62/69+24/24,
battery 2166/0, regressions effective 446/446, known-fast
25.4 ms, audit 905/280/18. Audit tier-1 queue item 2.
Shadow DOM is absent — this milestone is autonomous
custom elements without shadow; label honestly.

## Scope

1. `window.customElements` CustomElementRegistry via
   registry: define(name, ctor[, options]), get, getName,
   whenDefined (promise), upgrade(root).
2. Validation per spec: valid custom element name
   (lowercase, hyphen, not reserved), duplicate define
   throws, constructor must extend HTMLElement (honest
   check), extends option: customized built-ins only if
   honestly supportable, else explicit error recorded.
3. Lifecycle: constructor on createElement + parser
   upgrade, connectedCallback/disconnectedCallback on
   insert/remove (incl. subtree moves), attributeChanged
   Callback with observedAttributes, adoptedCallback if
   adoptNode exists. Reaction queue ordering honest:
   callbacks async microtask or spec-shaped; document.
4. Upgrade: elements parsed before define upgrade on
   define; :defined pseudo-class if selector engine
   supports adding it; ElementInternals/attachInternals
   only if honest subset, else absent recorded.
5. Per-realm registry isolation (iframe/worker absent
   or honest), form-associated custom elements out of
   scope recorded.

## Rules

- Honest labels, spec errors, known-fast under 50 ms.
- Gate 8-check CDP+BiDi: define/upgrade/lifecycle order/
  attributeChanged/whenDefined/errors/isolation; negctl
  M250 majority fail; M242-M250 gates green.
- Full suites sequential, drivers copied L= updated:
  battery x4+TND 104/47, fuzz, M11, regressions, raw,
  Gate3, jscompat. Resume exit markers.
- Evaluation §1-6, §7 parent. Docs real counts.
  No commit/push/dashboard.
