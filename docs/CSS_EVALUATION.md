# CSS Evaluation — Milestone 2 (2026-11-06)

**Status: M2 implemented and verified.** Hand-written CSS (same ownership
argument as M1's HTML parser, zero external dependencies), integrated
with the DOM through `veyra-style` and the `Engine` facade.

## Coverage per subsystem

| Subsystem | Status | Evidence |
| --- | --- | --- |
| CSS tokenizer (Syntax Level 3) | Implemented | 9 unit tests: ident/function/at-keyword/hash, escapes (`\41`→`A`, `\0`→U+FFFD, surrogate→U+FFFD), strings/bad strings (incl. CRLF), numbers/dimensions/percentages, comments/CDO/CDC, unterminated input, bad URLs, quoted URLs |
| Typed values | Implemented | `CssValue` (Keyword/Number/Length/Percentage/Color/Url/Str/Function/List/Var/Initial/Inherit/Unset); `parse_color` for `#rgb/#rgba/#rrggbb/#rrggbbaa`, ≥30 named colors, `rgb()/rgba()/hsl()/hsla()` (comma and space/`/` forms, `%` components) |
| Selector AST + parsing | Implemented | Combinators, attr ops (`= ~= |= ^= $= *=`, `i` flag), `:first/last/only-child`, `:first/last-of-type`, `:nth-child/last/of-type` (An+B incl. `odd`/`even`), `:not()` (single compound only), `:root`, `:empty`, `::before`/`::after` (+ legacy `:before`/`:after`); specificity incl. `:not()` argument; no regex used |
| CSS parser / CSSOM | Implemented | Qualified rules, declarations, `!important`, `@media`/`@import`/`@font-face`/`@supports`, unknown at-rules kept for serialization, error recovery (bad selector drops only that rule, bad declaration dropped, unclosed block, stray `}`), serialization round-trip |
| Selector matching | Implemented | Type/universal, id, class, all attr ops, all four combinators, pseudo-classes above; element-siblings only for structural pseudo-classes (Selectors 4); `:empty` = no child nodes except comments |
| Cascade | Implemented | Rank order normal UA < normal Author < normal Inline < `!important` Author < `!important` Inline < `!important` UA; specificity, then source order; shorthand expansion before cascade; invalid values dropped |
| Inheritance / computed | Implemented | Inherited properties (color, font-*, line-height, text-align, visibility, white-space, custom props) inherit; others take initial values; `inherit`/`initial`/`unset` resolved; `var()` with fallback, inheritance and cycle → unset (depth guard 10) |
| Shorthands | Implemented | `margin`/`padding` (1–4 values), `border` (width/style/color any order), `background` (color extracted + original kept), `font` (style/weight/size[/line-height]/family; missing parts → initial) |
| Custom properties | Implemented | `--*` kept verbatim (case preserved), inherited, resolved via `var()` with fallback and cycle detection |
| DOM integration | Implemented | `<style>` collection in document order (`type` other than `""`/`text/css` skipped), inline `style` attributes, `<link rel="stylesheet">` recorded unfetched, `StyleEngine` dirty flag + document-pointer cache, `Engine::computed_styles()` recomputes only when dirty/document changed, `Engine::mark_styles_dirty()` for shells after direct DOM mutation |
| UA stylesheet | Implemented | Parsed from a literal: block/inline/inline-block defaults, `head/title/style/script/meta/link {display:none}`, `body{margin:8px}`, `h1–h6` sizes/weights, `a{color:#0000ee}`, `ul/ol{padding-left:40px}`, `p{margin:16px 0}` |

## What is NOT implemented (honest gaps)

- **@media evaluation (M12):** conditions are evaluated
  against the viewport at compile time: `max/min-width` /
  `max/min-height` (px, inclusive), `orientation`,
  combinators `and` / `,` / `not` / `only`, nested
  `@media` (both must apply); malformed conditions fail
  closed (rule does not apply, no crash). NOT evaluated:
  exact `(width:…)` / `(height:…)`, range syntax,
  `em`/`rem`/`%` units, `resolution` / `hover` / `pointer` /
  `prefers-*` / `aspect-ratio`, `or` keyword. `Engine::resize`
  re-evaluates; styles are re-computed only when the sheet
  set is media-dependent. Full record:
  `docs/RESPONSIVE_EVALUATION.md`.
- **Cascade layers (`@layer`), user origin, `!important` user origin:**
  no `User` origin exists; layers are parsed as `Unknown` at-rules.
- **@import fetching:** parsed (`url` + media) but never fetched — no
  networking in M2. External sheets are recorded in `ExternalStylesheet`.
- **Complex `:not()`:** Selectors 4 complex selectors inside `:not()`
  are rejected; only a single compound selector is accepted.
- **Namespaces in selectors** (`*|div`, `svg|*`): parse error, documented.
- **@supports evaluation:** not evaluated; treated as applying.
- **Per-node mutation invalidation:** DOM tree ops do not notify the
  engine. Invalidation is at document-load granularity; shells must call
  `Engine::mark_styles_dirty()` after direct mutation (tested).
- **WPT CSS:** the WPT CSS suites are testharness (JS-driven) and cannot
  run without a JS engine (Phase 4). **No WPT CSS coverage is claimed.**
  Instead: curated cases from CSS Syntax Level 3 / Selectors 4 examples
  plus hand-written parser/matching/cascade tests (see below).
- **Properties beyond the M2 list:** only the 19 prioritised properties
  (+ longhands) are computed; unknown properties are dropped by the
  cascade. `background` longhands other than `background-color` are not
  computed (the shorthand itself is kept in the computed map as-is).

## Tests

`cargo test` (2026-11-06): **106 passed, 0 failed** (baseline 63 + 43 new).

- `veyra-css` — 22 unit tests (tokenizer 9, value 2, selector 4, parser 7).
- `veyra-style` — 16 unit tests (matching 3, cascade 3, properties 3,
  computed 7).
- `veyra-engine-api/tests/css.rs` — 5 integration tests (style+inline,
  link recorded unfetched, mutation+`mark_dirty` recompute, invalid CSS
  in `<style>`, single-node computed style).
- All 63 M1 tests still green, including the WPT tree-construction
  harness (77.8%, unchanged) and DOM invariants.

## Fuzzing

- `veyra css-fuzz --iterations 5000` (release, seed `0x0043535320261106`):
  **5,000 iterations, 0 panics**, slowest iteration 4,946 µs (#3843).
  Fuzzes CSS parsing + selector parsing + style computation under
  `catch_unwind`; no crashes directory was created.
- `veyra fuzz --iterations 1000` (HTML, re-run for M2): 1,000 iterations,
  0 panics, slowest 393 µs.

## Benchmarks (release, same machine as M1)

See `docs/BENCHMARKS.md` for the full table. CSS, median of 7:

| Bench | Input | Median | Throughput |
| --- | --- | --- | --- |
| css-tokenize | 36,890 B | 0.96 ms | 38.47 MB/s |
| css-parse | 36,890 B | 3.61 ms | 10.21 MB/s |
| selector-parse | 78 B | <0.01 ms | — |
| style-compute | 42,933 B (200 rules, 204 elements) | 107.53 ms | 0.40 MB/s |

Style computation is the slowest part and is **not** optimised in M2:
every `compute()` re-matches every rule against every element
(800 style rules × 204 elements in the bench input) with no rule
indexing and no incremental recomputation. That is a known baseline,
not a claim: rule indexing by id/class/tag and dirty-subtree
recomputation are the Phase 2 follow-ups, to be done after profiling,
not before. The HTML parser re-measured in the same run at
13.30 / 14.56 / 10.91 MB/s (small/medium/large) — faster than the
M1 run (6–7 MB/s); the difference is run-to-run machine variance on
the shared sandbox VM, not a code change to the HTML parser, and is
recorded as measured, not as an improvement claim.

**M11 update (2026-11-07):** the M2 baseline is now history.
Style-compute is 190.53 → 19.52 ms (9.76×, `veyra bench`,
median of 7, 3× after runs — `docs/PERFORMANCE_EVALUATION.md`
§3.6): allocation-free structural pseudos
(`sibling_position` / `type_position`), per-pass sibling
cache (`MatchContext`), compiled sheets + rule index
(`veyra-style/src/compiled.rs`, pre-filter only — candidates
still tested with the full matcher in rule order), and
`Rc<ComputedStyle>` sharing in the layout build. The style
hash (`m11_style_hashes_unchanged`) proves computed styles
are byte-identical before/after. Remaining in the
`:nth-child` slice: ~0.48 µs per evaluation of matcher
call-chain overhead (40,000 evaluations) — see
`PERFORMANCE_EVALUATION.md` §6 #6.

## Decisions (see also `ENGINE_DECISIONS.md` §M2)

- Hand-written CSS parser, not `cssparser`/`selectors`: same ownership
  argument as M1 + zero dependencies. Stylo remains forbidden.
- `:first-child`/`:nth-child` count **element siblings only** (Selectors 4),
  not all child nodes — a literal reading would make whitespace text
  nodes break every `:first-child` in parsed HTML.
- `@media` subset (empty/`all`/`screen` only) rather than a fake
  evaluator that would silently mis-apply rules.
