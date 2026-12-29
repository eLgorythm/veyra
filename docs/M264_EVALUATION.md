# M264 Evaluation — Selector pseudo-class batch

## 1. Scope delivered
On M265 (`a4df86a`), 9 source files +1052/−57, gate twins
`playwright-m264-selector.mjs` + `puppeteer-m264-selector-bidi.mjs`.
State pseudos real: `:hover`/`:active` (mouse path, ancestors),
`:focus`/`:focus-visible`/`:focus-within`, `:checked`,
`:disabled`/`:enabled` (fieldset/legend), `:link`/`:any-link`,
`:visited` honest false, `:target`, `:lang()`, `:dir()`,
`:only-of-type`, `:nth-last-of-type`. Functional: `:is()`/
`:where()` forgiving lists, `:not()` complex/list, `:has()`
relative (descendant/`>`/`+`/`~`), Selectors 4 specificity
(is/not/has = max argument, where = zero). Base rule survives
an unknown-pseudo sibling in the same list. Style-sharing key
extended (interaction flags, checked/disabled signature, target;
`:has` disables sharing for the pass).

## 2. Evidence (logs `~/workspace/m264-logs/`)
- Gate twins CDP+BiDi **8/8 both**; negctl M265 **0/8**.
- Prior gates M242–M265 green except M251 CDP 8/9 in-suite
  (see §4), negctls fail as expected.
- Battery: default **2183/0** (rerun3; first attempts died
  linker bus-error/disk quota, 0 tests), realtext **2205/0**,
  nodefault **2183/0**, stub **89/0**, TND **104/47**
  canonical, fuzz 2000/0, M11 hashes unmoved.
- Regressions **470/476** in-suite → effective **472/476**:
  antre3a×2 bogus-font environment, modern-probe×2 external
  live-site, m260-flush timing (rerun isolated **8/8**),
  first-use known-fast (see §4). Raw **17/17**, Gate3
  **23/23**, jscompat **149/149**.
- Binary shas stable pre/post battery + final rebuild:
  debug `d7bbb8eb`, release `b835d916`, release 69,160,064 B.

## 3. Known-fast
Median 55.1/55.4ms vs 50ms pin in isolated reruns — but the
M265 negctl binary measures **60.3ms** on the same machine in
the same window, so this is machine load, not an M264
regression. Pin not moved; parent to re-measure.

## 4. Incidents (honest)
Builder errored infra mid-chain; driver in fact kept running.
Resume agent briefly started a duplicate default battery
concurrently with gates — killed its own duplicate, original
driver finished untouched. That concurrent load explains
in-suite timing fails (m260, first-use, M251 `:defined` color
8/9; M251 rerun isolated **9/9**). Disk-quota/bus-error killed
default battery three times before rerun3 green after orphan
cleanup, `CARGO_BUILD_JOBS=2`.

## 5. Honest remainders
`:visited` always false (privacy-correct shape, no history
store); `option:checked` attribute-only (live select overlay
not read); `:has` disables style sharing for the pass
(performance, correctness first); `:dir(auto)` simplified
strong-character scan.

## 6. Files
9 source files, 2 new gate twins, plan + this evaluation.
`docs/JIT_PRD.md` untouched. Uncommitted.

## 7. Parent verdict

## 7. Parent verdict

Parent-verified 2026-12-29: gate CDP rerun 8/8 personally,
debug sha d7bbb8eb matches. Known-fast over pin under
parallel JIT load; negctl slower in same window, not an
M264 regression, pin unmoved. DONE.
