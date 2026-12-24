# M239 Evaluation — CSSOM Tier 1 utuh (live model)

Plan: `docs/M239_PLAN.md`. Basis: riset Guin 2026-12-24 +
verifikasi parent (`research_notes/verifikasi-cssom-guin-2026-12-24.md`).
Baseline M238 (`1d3c947`): battery 2136/0, regressions 428/428,
TND 104/47 (known M227 rename delta), gate READY.
Spec: CSSOM Editor's Draft (not the 2021 TR).

## What was already there (audit)

M223 snapshot: `document.styleSheets` was a fresh plain-object
array per access (`bindings.rs`), `cssRules` plain objects
(type 1/3/4/5, conditionText, nested arrays), external `<link>`
sheets with empty `cssRules`, no insert/delete, no
`CSSStyleSheet` constructor, no MediaList/CSSRuleList, no
`adoptedStyleSheets` (comment only in shadow_bindings). The
parser/AST and cascade were complete; the missing piece was
the live object model + invalidation, exactly as Guin framed.

## What was built

- **Model** `crates/veyra-css/src/cssom.rs`: shared
  `SheetState`/`RuleNode` (`Rc<RefCell<>>`), ED state items
  (origin-clean, constructed, disallow-modification,
  constructor document, stylesheet base URL, media, disabled,
  title, alternate, owner/parent), adopter reverse index with
  multiplicity, stable rule identity, change-kind recording
  (Insertion/Removal/DeclarationsOnly/SelectorOrCondition/
  SheetSetOrderChange/GenericFull) + generation. Conversion
  both ways with the parsed AST; `materialize()` clones the
  live tree for the cascade (coarse full invalidation, always
  correct). Unknown at-rules dropped from the model
  (@keyframes/@page — no fake objects); `@namespace` modeled.
- **Storage**: opaque `sheet_state`/`adopted_sheets` fields on
  `veyra-dom::Node` (`Rc<dyn Any>` — dom stays dependency-free).
  Style-element text re-syncs on divergence (author
  textContent wins; CSSOM mutations don't touch text);
  media/disabled/title/rel attributes sync without clobbering
  CSSOM-side mutations.
- **Cascade**: collect materializes live state for `<style>`,
  adopted sheets after same-root style/link (document +
  shadow, duplicates kept), shadow root joins composed walk
  so `shadow_compiled` reads its adopted list. Engine
  populates `<link>` state in place on fetch (original
  unexpanded rules, href = final URL, origin-clean =
  same-origin or CORS ACAO grant), memoizes expanded
  `@import` children for `CSSImportRule.styleSheet`, and
  re-expands CSSOM-mutated external sheets at entry points.
- **Bindings** `crates/veyra-js/src/cssom_bindings.rs`:
  StyleSheet/CSSStyleSheet/CSSRule + 9 subtypes, StyleSheetList,
  CSSRuleList, MediaList, CSSStyleDeclaration (shared proto
  with `element.style`), all live proxies with stable identity
  (refs cache by model id). `styleSheets` Document+ShadowRoot
  SameObject (adopted excluded), `cssRules` SameObject with
  SecurityError when not origin-clean.
- **insertRule/deleteRule** ED order: sheet level
  SecurityError → NotAllowedError → parse SyntaxError →
  @import-into-constructed SyntaxError → IndexSize/Hierarchy/
  InvalidState; grouping level index check before parse.
  `@charset`/unknown/two-rules/empty = SyntaxError; late
  @import and style-before-import = HierarchyRequestError;
  @namespace into non-import list = InvalidStateError.
  Deprecated `rules`/`addRule`/`removeRule` over the same paths.
- **Constructable**: `new CSSStyleSheet({baseURL, media,
  disabled})`; baseURL resolved against constructor document
  base, unresolvable → NotAllowedError (WPT
  constructable-baseURL; ED silent), href = document base URL
  (ED location). `replaceSync`/`replace` drop @import (never
  fetched), NotAllowedError on non-constructed/disallow
  (throw / reject), disallow flag held across parse.
- **adoptedStyleSheets** ObservableArray Document+ShadowRoot:
  assign/push/pop/shift/unshift/splice/index/length/delete,
  atomic validation (non-sheet TypeError; non-constructed or
  cross-document NotAllowedError), duplicates not
  deduplicated, shared mutation propagates to all adopters.
- **MediaList**: mediaText/length/item/index/appendMedium
  (duplicate no-op, unparseable → `not all`)/deleteMedium
  (NotFoundError), SameObject, PutForwards on
  sheet/import/media-rule `.media`.
- **Declaration**: cssText/length/item/get/set/remove/
  priority, custom properties case-sensitive verbatim
  (`--X` ≠ `--x`, also fixed in `element.style` setProperty
  family + apply_declaration), important, supported shorthand
  stored whole, unsupported property silent no-op (never
  fake-stored), named camel/kebab access via proxy traps.
- **LinkStyle**: `.sheet` + disabled/media/title reflection
  on HTMLStyleElement/HTMLLinkElement.

## Evidence

- Gate `playwright-cssom.mjs` + BiDi twin: **8/8 + 8/8**.
  Negctl vs M238 binary: **0/8 both paths**.
- Unit: `veyra-css` cssom model 7/7;
  `crates/veyra-js/tests/cssom_tier1.rs` 6/6.
- Battery: default **2149/0** (=2136+7 model+6 bindings),
  realtext **2171/0**, nodefault **2149/0**, stub **89/0**,
  TND **104/47** exit 101 (failed set = canonical 47 except
  known M227 rename; first TND attempt failed to compile —
  `descendants_inclusive` gated behind `resources` in the new
  live-style path — fixed fully-qualified, gate re-run 8/8
  both on the rebuilt binary), fuzz 2000/0, M11 style+geometry
  exit 0, hashes unmoved.
- Regressions **426/430** first pass: CDP modern-probe hit
  the 900s timeout (BiDi twin passed), two stale absence pins
  flipped by this milestone (`playwright-open-pins-depth`
  insertRule/adoptedStyleSheets, `playwright-shadow-deviations`
  adoptedStyleSheets/CSSStyleSheet — pins updated, both green
  isolated rerun; BiDi twins updated before their runs and
  passed in-suite), `puppeteer-first-use-bidi` known-fast
  timing flake (median 52.6ms, rerun 50.5ms, still over its
  threshold; nav-timing, not CSSOM). Effective **429/430**
  with pin reruns + modern-probe CDP isolated rerun exit 0.
  Raw **17/17**, Gate3 **23/23**,
  jscompat **149+149+6** (first attempt aborted on sha guard
  after battery feature variants relinked the debug binary;
  re-run after rebuild).
- Binary sha256: debug
  `c489d1161cbca52003dbcf5e2f6959c181b739722d5a87c4cfbc1a77c3f57339`,
  release
  `472a67a597cb84c4e53156e7669411b3201434ec5de5fa4a83297e8b6c7d7ebb`.
- A VM restart killed the regression driver at 106/430
  (modern-probe); resumed via exit markers, no green phase
  rerun.

## Honest remainders

- Tier 2 (plan): nested-declaration grouping insert is
  SyntaxError today; `conditionText` getter-only; keyframes
  mutation absent (unknown at-rules dropped from model, so
  `@keyframes`/`@page` never appear in cssRules and are lost
  on materialize — no animation engine, no visual change);
  serialization is author-spelling-stable, not canonical;
  invalidation is full recollect (change kind recorded).
- `CSSStyleRule` has no grouping members (no style-rule
  nesting in the AST — absent, not fake), deviating from ED
  CSSStyleRule:CSSGroupingRule.
- Declaration `length` counts declarations, not expanded
  longhands (consistent with existing `element.style`);
  `getPropertyValue` of a longhand whose shorthand is stored
  returns "" (same existing limitation).
- Live `getComputedStyle` before the next entry point may
  miss `@import`ed rules of a just-mutated external/inline
  sheet (materializes unexpanded; re-expansion at entry).
- `replace()` parses synchronously (promise still settles
  async); adopted assignment accepts array/array-like, not
  arbitrary iterables; adopted index beyond length throws
  NotAllowedError; length-grow throws NotAllowedError.
- `CSSImportRule.styleSheet` is null when the import was not
  fetched (supports mismatch / failure) — spec-allowed.
- Frame documents: adopted sheets cascade in frame style
  pass; frame-realm CSSOM identity not separately gated.
- Named access `styleSheets[title]` absent (deferred).
- Worker realm: no CSSOM globals (correct — not exposed).

## §7 Parent verdict

(parent fills)

## §7 Parent verdict (2026-12-25)
DONE parent-verified. Sha debug c489d116 cocok; gate parent 8/8 CDP +
8/8 BiDi; battery parent 2149/0. Builder: negctl M238 0/8 dua jalur,
regresi efektif 429/430 (satu flake timing puppeteer-first-use-bidi
dikenal, modern-probe timeout lolos rerun terisolasi, 2 pin absensi
lama berbalik oleh milestone ini dan diupdate), TND 104/47 identitas
kanonis kecuali rename M227, M11 hash tak bergerak, raw 17/17,
Gate3 23/23, jscompat 149+149+6.
Basis riset Guin terverifikasi parent sebelum Gas
(research_notes/verifikasi-cssom-guin-2026-12-24.md).
Sisa jujur: grouping nested-declaration Tier 2, conditionText
getter-only, @keyframes/@page absen dari cssRules (bukan objek palsu),
serialisasi author-spelling, invalidasi full recollect, CSSStyleRule
tanpa grouping member, declaration length per deklarasi bukan
longhand, replace() parse sinkron, named access styleSheets[title]
absen.
