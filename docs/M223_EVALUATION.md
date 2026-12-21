# M223 Evaluation — @container queries

Queue #61. Baseline M222 battery 2098/2120/2098, regression 394/396,
jscompat 149+149+6, matrix 221/136, TND 104/47 exact, M11 unmoved.

## Implementation
- `CssRule::Container { name, condition, rules }` parsed from
  `@container [name] <condition>` (veyra-css parser/stylesheet,
  serialization round-trips).
- Properties `container-type` (normal/inline-size/size),
  `container-name`, and the `container` shorthand
  (`name / type`, type-only, name-only). Stored in computed
  style only when declared (initial fallback on read), so the
  M11 style hash does not move.
- Compiled rules carry their enclosing container queries;
  per-element filtering selects the nearest ancestor container
  (named queries select by name), evaluates size features
  (min/max/exact width/height, inline/block-size) with the
  media evaluator. `inline-size` containers reject block-axis
  features. No eligible container = query false.
- Container sizes: laid-out content-box sizes fed back from
  engine-api after layout (one guarded style+layout repass when
  sizes move); before first layout, definite px width/height
  from computed style is the fallback. Sharing cache bypassed
  while container rules exist.
- CSSOM tier 1: `document.styleSheets` snapshot with recursive
  `cssRules` (conditionText, containerName, selectorText,
  style.cssText, standard type numbers where defined).
- Pin update: `@media (width: 500px)` exact-size feature now
  evaluates (was pinned malformed); em/empty still fail closed.

## Gate
8/8 Playwright CDP + 8/8 Puppeteer BiDi
(`playwright-container.mjs` / `puppeteer-container-bidi.mjs`):
min-width, nearest ancestor, named selection, no-container +
computed type/name, size height vs inline-size rejection,
fluid % width via layout feedback, dynamic resize flip,
CSSOM container rules. Negctl M222 binary 0/8 both paths.

## Suites (builder)
- Battery 2099 / 2121 effective (realtext 2119 + 2 known flakes
  green on isolated rerun: m12 probe, microbench) / 2099
- Stub 89/0, TND 104/47 exact canonical, fuzz 2000/0, M11 ok
- Regressions 397/398 (playwright-modern-probe timeout;
  puppeteer modern-probe passed this run)
- Raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136
- Sha debug 5212f2aa at gate time (4a0f2d0f after battery
  feature-cycle rebuilds), release 6f28c404

## Honest remainders
- No style() container queries (unknown feature = false).
- No range syntax `(width >= 400px)` (malformed = false).
- No container query length units (cqw/cqi/...).
- No containment side effects: container-type does not apply
  layout/style/size containment to the container itself.
- Feedback is one extra pass; pathological oscillation is
  accepted after that pass, not iterated to fixpoint.
- getComputedStyle during initial script execution sees the
  pre-layout fallback (definite px only) until a layout pass.
- Shadow-DOM container ancestors use composed parents; not
  gate-tested. Frame documents: per-document style engine,
  container feedback is top-document only.
- CSSOM: no insertRule/deleteRule, external sheet cssRules
  empty (href only), no CSSContainerRule constructor/instanceof.

## §7 Parent verdict
(pending parent verification)

## §7 Parent verdict (2026-12-22)
DONE parent-verified. Sha debug 5212f2aa matches builder gate sha;
parent gate 8/8+8/8; parent battery 2099/0. Builder tally accepted:
2099/2121/2099, negctl 0/8, TND exact, regressions 397/398, raw 17/17,
Gate3 23/23, jscompat 149+149+6, matrix 221/136. Remainders: no style()
queries/range syntax/cq units/containment side effects, one-pass feedback.
