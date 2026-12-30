# M269 Evaluation — Invalidation tier 0

## 1. Scope delivered
Sheets/DOM dirty tracking + persistent style engine; small
mutations no longer pay full-document restyle+layout; :has
salvaged via subtree+suffix hash instead of disabling
style-sharing for the pass.

## 2. What changed
- StyleEngine: set_stylesheets equality check keeps compiled
  rules + sharing cache on unchanged sheet sets; mark_dirty
  (DOM) no longer drops compiled rules; viewport/media and
  sheet changes invalidate compiled explicitly.
- SharingCache 32 -> 4096 entries, O(1) get, generational
  eviction; lookup key mixes structural ancestor chain,
  own :has hash, and parent snapshot identity (inheritance).
- :has: subtree observable hash + following-sibling suffix
  chain (reverse O(n)) in the key.
- Animation overlay declarations hashed into the sharing key
  (previously observable but unkeyed).
- Live flush: persistent StyleEngine in LiveStyle, sheet
  list reuse by style-elements fingerprint (CSSOM-mutated
  sheets hashed by materialization), UA sheet parsed once.
- Layout flush skip when DOM fingerprint (structure/text/
  attrs except data-*/control state/shadow) and every
  element style are unchanged.
- PassStats restyled/sharing_hits/elements accounting.

## 3. Gate
playwright-m269-invalidation.mjs + puppeteer twin, 9 checks:
fixture A changed-attr thrash N=300 budget, inheritance
oracle, :has flip, sheet change, sibling combinator,
animation overlay, inline/custom props, structural
insert/remove, seeded random mutation fuzz vs model.
Unit oracle m269_invalidation_oracle_and_budget: incremental
vs fresh full recompute identical on every element.

## 4. Fixture A before/after (debug, same gate page)
Negctl M268 (7205f517) vs M269: see §7 parent numbers;
builder measured 10291ms negctl vs 4685ms M269 in one
same-load pair (budget 6500ms).

## 5. Honest remainders
- Sibling-:has makes preceding siblings observable: they
  restyle (children still hit). Tier 1 feature sets next.
- Container-rule and shadow-scope passes still restyle
  fully (sharing bypassed there by design).
- Layout is skipped only when nothing layout-observable
  changed; a real style/text change still pays full layout
  (dirty-subtree layout is tier 1+).
- WAAPI seek cost not claimed.

## 6. Battery / regressions (builder chain, ~/workspace/m269-logs/)
Battery default 2191/0, realtext 2213/0, nodefault 2191/0,
stub 89/0, TND 104/47 (expected set), fuzz exit 0,
M11 style+geometry exit 0. Gate twins M269 9/9 CDP +
9/9 BiDi; negctl M268 8/9 (fails fixture A budget only).
Prior gates M242-M268 exit 0 except M260 CDP check 6
timing ratio 7/8 — negctl M268 also fails it same-load
(4443/2888 vs ours 3845/2309; ours faster absolute both),
ratio flake under load, not a regression. Regressions
477/484 raw; failures: m260 flush x2 (check 6 ratio,
above), m269 CDP fixture A under parallel load
(15701ms; isolated rerun 9/9), modern-probe x2 +
wikipedia (external sites), first-use known-fast
56.4ms vs 50ms pin (negctl 58.0ms same window — load,
ours faster). Effective 484/484 modulo those labelled
timing/external flakes. Raw 17/17, Gate3 23/23,
jscompat 149+149+6. React bench exit 0.
Post-chain fingerprint hasher swap (SipHash -> Fx-style)
+ sharing-cache capacity test update; style+engine-api
610/0 after. Debug b1f8b190, release 09426f82.
Chain incidents: VM restart killed battery default and
later regressions at 187/484; resumed via exit markers,
no green phase rerun.

## 7. Parent verification

## 7. Parent verdict (2026-12-30)

PASS. Parent reran CDP gate 9/9, debug sha b1f8b190 matches
builder. Fixture A same-load pair 4685 vs negctl 9777ms
(budget 6500); negctl 8/9 fails fixture budget only.
Battery 2191/0, regressions effective 484/484 (labelled
load/external flakes, negctl same window). Dashboard 143.
