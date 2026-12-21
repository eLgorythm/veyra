# M86 Plan — SVG `document.createElementNS` (DOM-level, Tier 1)

Milestone 7 of the finish-everything chain (El 2026-11-13 05:00; M79 PARKED, Bab IV EXCLUDED).
Parent audit: fresh, 2026-11-16, from the repo.

## §0. Decisions, in order — resolve FIRST, report in eval §1

### §0.1 Scope is DOM-level ONLY — no SVG rendering

Zero `svg`/`Svg` exists in `veyra-layout`, `veyra-paint`, or
`veyra-style` (verified by grep). M86 changes NO layout/paint/style
code: an `<svg>` keeps laying out exactly as it does today (unknown
inline element, no rasterization). Rendering SVG shapes (rect/circle/
path, viewBox, fills) is a separate milestone, not smuggled in here.
The M71 gap being closed is the API: `createElementNS` does not
exist at all (zero occurrences in the Rust code — the probe's
"not a callable function" is `document.createElementNS` being
`undefined`).

### §0.2 The M67 comment is STALE — record the correction

`bindings.rs:6773-6782` says "Veyra parses no SVG (a standing
limitation), so no element is ever an instance". That premise is
FALSE: the HTML parser has full foreign-content SVG handling
(`tree_builder.rs`: `adjust_svg_tag_name`/`adjust_svg_attr_name`,
`Namespace::Svg` at :1189/:1193/:1753/:2543/:2697/:2746, foreign
content at :1114/:1152/:1243). Parsed `<svg>` elements EXIST with
`Namespace::Svg` — but today they get `HTMLUnknownElement`
prototypes, because `prototype_for` (`bindings.rs:950`) dispatches
on tag ONLY and never looks at the namespace. M86 fixes the
parsed-element prototype too, not just the new API.

### §0.3 `prototype_for` dispatches on namespace first

- `Namespace::Svg` → the `SVGElement` prototype (ALL SVG tags
  share it in Tier 1 — NO per-tag `SVGSVGElement` /
  `SVGRectElement` constructors yet, documented).
- `Namespace::MathMl` → the `Element` prototype directly (NOT
  `HTMLElement` — MathML elements are not HTML elements; today
  they wrongly get `HTMLUnknownElement` → `instanceof
  HTMLElement` is true for them, which M86 fixes).
- `Namespace::Html` → the existing tag table (unchanged).
- `Namespace::Other` (§0.5) → the `Element` prototype directly.

### §0.4 `tagName` uppercases ONLY for HTML-namespace elements

The getter (`bindings.rs:3082`) unconditionally
`.to_ascii_uppercase()`s the stored tag. For foreign elements the
spec returns the qualified name as-is (`foreignObject`,
`linearGradient`, `textPath`). M86: uppercase iff
`namespace == Html`, else return the stored form. This fixes
parsed `<foreignObject>` reporting `FOREIGNOBJECT` today.

### §0.5 Namespaces: three known + `Other(String)`

`Namespace` (`veyra-dom/src/node.rs:46-50`) is `Html | Svg |
MathMl`. `createElementNS` must also accept ARBITRARY namespace
URIs (spec-valid, e.g. `urn:example:foo`) — extend the enum with
`Other(String)`. The compiler enforces exhaustiveness: the
`namespaceURI` getter (`bindings.rs:1700-1706`) gains an `Other`
arm returning the stored URI; `tree_builder` uses `matches!`
patterns that still compile. Resolution rule (document is always
HTML): `null`, `undefined`, or `""` namespace → `Namespace::Html`;
`"http://www.w3.org/1999/xhtml"` → `Html`;
`"http://www.w3.org/2000/svg"` → `Svg`;
`"http://www.w3.org/1998/Math/MathML"` → `MathMl`; anything else →
`Other(uri)`. Qualified name: lowercased ONLY when the resolved
namespace is Html; kept as-is for Svg/MathMl/Other.
**Nullable-arg trap:** `arg_string` coerces JS `null` to the
string `"null"` — the namespace arg MUST check `args[0].is_null()`
explicitly before `arg_string`. (The qualifiedName arg is
non-nullable DOMString, so `null` → `"null"` via `arg_string` is
correct WebIDL behaviour.)

### §0.6 Qualified-name validation (Tier 1 errors, all cheap string checks)

Pure-Rust helper (M83/M84 precedent — plain `#[test]`s, no Boa
runtime): split `qualifiedName` on the FIRST `:` into
`(prefix, localName)`; validate: empty qualifiedName →
`InvalidCharacterError`; any char in `{' ', '<', '>', '/', '=',
'"', '\'', '\t', '\n', '\r'}` (the same set `createElement`
uses) → `InvalidCharacterError`; more than one `:` or empty
localName → `InvalidCharacterError`; prefix present with a null
namespace → `NamespaceError`; prefix `"xml"` with namespace ≠
`"http://www.w3.org/XML/1998/namespace"` → `NamespaceError`;
qualifiedName `"xmlns"` or prefix `"xmlns"` → `NamespaceError`.
Storage: the `tag` field holds the FULL qualified name (so
`tagName` works with no `Node` change); `localName`/`prefix` are
derived by splitting on `:`. Add `localName` + `prefix`
accessors (cheap, part of the observable surface; neither exists
today — only `tagName` does).
Error objects: named `Error` via `throw_named` (M84 convention).

### §0.7 The `SVGElement` prototype must be STORED in refs

It is built (`bindings.rs:6783-6785`) but never stored — only used
to build the abstract constructor. M86 stores it under
`__SVGElement_proto` (via `proto_key_for_ctor("SVGElement")`) so
`prototype_for` can return it. The constructor stays abstract
(`Illegal constructor`), prototype chain `SVGElement` →
`Element.prototype` (unchanged, matches Chrome).

## §1. Scope: Tier 1 floor (hard)

- `document.createElementNS(namespace, qualifiedName)` per
  §0.5/§0.6, next to `createElement` (`bindings.rs:3303`).
- `prototype_for` namespace dispatch (§0.3) — parsed `<svg>` /
  `<math>` elements get the right prototype too.
- `tagName` case fix (§0.4); `localName` + `prefix` accessors
  (§0.6); `SVGElement` proto stored in refs (§0.7);
  `Namespace::Other(String)` (§0.5).
- `namespaceURI` already works (M48) — the gate asserts it for
  all four namespace kinds.

NOT in M86 (Tier 2+, listed explicitly): SVG rendering/layout/
paint of any kind; per-tag SVG constructors (`SVGSVGElement`,
`SVGRectElement`, …); `SVGSVGElement` IDL (`width`/`height`/
`viewBox`); `MathMLElement` global; `innerHTML` SVG changes
(the parser already handles it); XML-namespace special-casing
beyond the §0.6 error checks.

## §2. Gates

`cdp-svg.mjs` (`crates/veyra-devtools/tests/client/`) +
`puppeteer-svg-bidi.mjs` (`crates/veyra-bidi/tests/client/`), local
fixtures only.

| Group | What |
| --- | --- |
| 1 | presence: `typeof document.createElementNS === 'function'` |
| 2 | creation: `createElementNS(svgNS, 'svg')` → `tagName 'SVG'`, `namespaceURI` svg URI, `instanceof SVGElement` true, `instanceof HTMLElement` false, `instanceof Element` true; `createElementNS(svgNS, 'rect')` → `tagName 'RECT'`; `createElementNS(null, 'div')` → HTML div, `instanceof HTMLDivElement`; `createElementNS('', 'span')` → HTML; `createElementNS(xhtmlNS, 'div')` → HTML |
| 3 | qualified names: `createElementNS(svgNS, 'x:rect')` → `tagName 'x:rect'`, `localName 'rect'`, `prefix 'x'`; `createElementNS(svgNS, 'foreignObject')` → `tagName 'foreignObject'` (case kept) |
| 4 | errors: `''` → `InvalidCharacterError`; `'a b'` → `InvalidCharacterError`; `'x:rect'` with null ns → `NamespaceError`; `'xmlns'` → `NamespaceError`; `'xml:foo'` with svg ns → `NamespaceError` |
| 5 | parsed SVG: fixture HTML with inline `<svg><rect/><foreignObject/></svg>` → svg `instanceof SVGElement`, `namespaceURI` svg URI, rect child `instanceof SVGElement`, `foreignObject` tagName case-preserved |
| 6 | M71 payoff: the probe's exact check returns `'created:svg'` |
| 7 | other namespace: `createElementNS('urn:example:foo', 'bar')` → `namespaceURI 'urn:example:foo'`, `tagName 'bar'`, `instanceof Element` true, `instanceof HTMLElement` false |
| 8 | MathML: `createElementNS(mathmlNS, 'math')` → `namespaceURI` MathML URI, `instanceof Element` true, `instanceof HTMLElement` false |

## §3. Tests

`crates/veyra-js/tests/svg.rs`: Boa-runtime tests (creation,
prototypes, qualified names, errors, parsed-SVG fixture) +
pure-Rust `#[test]`s for the §0.6 qualified-name validator.
Grep both M81-lesson places for stale SVG-absence tests before
and after the build (the M71 probe checklist expects the throw
today — the probe scripts themselves are NOT edited; they are
diagnostic, and their `svg element` line flips from
`threw:not a callable function` to `created:svg` inside the
regression run).

## §4. Verification baselines (M85 PARENT numbers — do NOT copy older ones)

Battery: default **1338**, real-text **1358**, no-default **1338**,
stub **45**, TND **70/47**, M11 ✓✓, fuzz **2000/2000** (slowest
13,229 µs). Regressions baseline **85 → 87** (two new gate
scripts join the glob automatically — verify the count). Raw
**9/9**, Gate 3 **23/23**. Probes **11/11** both drivers.
Cross-check: new tests × 3 phases must close exactly against the
M85 sum (1338+1358+1338+45+70 = **4149/47**).

Eval: `docs/SVG_EVALUATION.md` (§§1–6 builder, §7 "[Parent fills in.]").

## §5. Driver + workflow rules (standing)

- Copy ALL FOUR drivers from `~/workspace/m85-logs-v/` into
  `~/workspace/m86-logs/` and update the hardcoded `L=` in EVERY one
  FIRST, then diff all of them against the previous milestone's before the
  first run (M80 lesson — a driver once overwrote the previous
  milestone's logs).
- Build the binary, not just the libraries (`cargo build --offline`, debug +
  release) before gates. Suites run SEQUENTIALLY; never a second full cargo
  run beside a live one. Each `muse.exec` is a fresh shell: prefix
  `export PATH="$HOME/.cargo/bin:$PATH"` AND `cd ~/workspace/veyra`.
- Gate scripts do NOT rebuild the binary. Gates run on an IDLE VM.
- Brevity guard: ALL long output to log files in `~/workspace/m86-logs/`;
  report back in ONE concise message: files changed, unit/gate/battery/
  regression/raw/Gate 3 numbers, deviations, open items. No pasted logs.
