# M230 Evaluation — dataset/DOMStringMap

Baseline M229: battery 2101/2123/2101, regressions 410/410,
TND 104/47 (known M227 rename delta), M11 unmoved.

## Scope delivered

- `HTMLElement.dataset` and `SVGElement.dataset`: a live
  `DOMStringMap`-like proxy (one per element, cached,
  `el.dataset === el.dataset`), six traps over the
  element's `data-*` attributes, re-read at call time —
  `setAttribute`/`removeAttribute` are reflected
  immediately and vice versa.
- Named getter: `dataset.fooBar` reads `data-foo-bar`;
  absent attribute → property absent (prototype members
  `constructor`/`toString` show through; a present
  `data-constructor` shadows them, Chrome parity).
- Named setter: stringifies the value, writes the
  converted attribute, records an Attributes
  `MutationEvent` like `setAttribute`; a name containing
  `-` followed by an ASCII lowercase letter throws a real
  `SyntaxError` `DOMException` (code 12) and writes
  nothing.
- Named deleter: removes the converted attribute, returns
  true even when absent.
- Enumeration: supported names in attribute order
  (`Object.keys`, spread, `Object.entries`,
  `JSON.stringify`); descriptors are plain
  writable/enumerable/configurable data descriptors.
- `DOMStringMap` global: abstract constructor (`new
  DOMStringMap()` throws `TypeError`),
  `el.dataset instanceof DOMStringMap`,
  `[object DOMStringMap]`.

## Honest remainders

- `Object.defineProperty` on the map is not trapped (no
  `defineProperty` trap in the six-trap precedent): it
  defines an expando on the target, shadowed by the named
  getter only when the attribute exists. Assignment is
  the spec path.
- Plain `Element` (MathML etc.) has no `dataset`, as in
  Chrome; only HTMLElement/SVGElement carry it.
- Duplicate conversions (foreign elements with both
  `data-foo-bar` and a case-variant) report the first.

## Numbers

- Gate: 8/8 Playwright CDP + 8/8 Puppeteer BiDi
  (`playwright-dataset.mjs` / `puppeteer-dataset-bidi.mjs`);
  negative control vs M229 binary: 0/8 both paths.
- Battery: 2105/2127/2105 (+4 new unit tests), stub 89/0,
  TND 104/47 (identity = canonical except the known M227
  rename), fuzz 2000/0, M11 unmoved.
- Regressions: raw 410/412, effective 411/412
  (`puppeteer-first-use-bidi` timing flake, isolated rerun
  green; `playwright-modern-probe` timeout, Wikipedia).
- Raw 17/17, Gate3 23/23, jscompat 149+149+6,
  capability matrix 221/136 (unchanged).
- Sha: debug `ca68b379`, release `881bdbdd`.
- Process note: a VM restart killed the driver at
  regression 320/412; resumed from exit markers after a
  default rebuild restored the debug sha, green phases not
  rerun.

## §7 Parent verdict

(parent writes this section)

## §7 Parent verdict (2026-12-23)
DONE parent-verified with parent fix: invalid dataset names no longer
match getter/has/delete (WPT PR 63341). Sha 73e65d4c; gate 8/8+8/8
after fix; battery 2104/1, the one failure m12 timing flake green
isolated rerun => effective 2105/0. Builder negctl 0/8 regressions
effective 411/412.
