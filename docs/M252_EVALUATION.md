# M252 Evaluation — :valid/:invalid + getComputedStyle completion

Plan: `docs/M252_PLAN.md` (gassed El 2026-12-27 06:24 WIB).
Baseline M251 `e752b07` (public `2394891`), dispatch
62/69 + 24/24, audit 905/280/18. Logs:
`~/workspace/m252-logs/`. Audit tier-1 queue item 3.

## 1. What was built

- **Validity overlay** (`crates/veyra-dom/src/validity.rs`):
  the style engine has no live `InputState`, so veyra-js
  pushes live fields (value/default/checked/indeterminate/
  files/custom-error/pattern-mismatch/select-missing/
  user-interacted) into a thread-local overlay keyed by
  node pointer (the M251 `DEFINED` pattern). Everything
  derivable from the DOM (attributes, tree, option
  defaults) is computed from the live tree, so untouched
  controls match correctly on first paint. The constraint
  bool mirrors M237 `compute_validity` flag-for-flag
  (valueMissing incl. radio groups/file/select placeholder
  label, email/url typeMismatch, pattern, length dirty
  approximation, numeric/temporal range+step, custom
  error); the gate pins agreement with `ValidityState`.
- **Pseudos** in selector parser + matching + sharing:
  `:valid` / `:invalid` (candidates only; barred controls
  match neither; form/fieldset aggregate over candidate
  descendants), `:user-valid` / `:user-invalid` (gated on
  typing/checking/submit-attempt interaction — a
  programmatic value set does not count), `:required` /
  `:optional`, `:read-only` (everything non-editable,
  incl. plain elements, per spec) / `:read-write`,
  `:placeholder-shown`, `:default` (checked attr, selected
  option, form default button), `:indeterminate`
  (checkbox overlay, radio group none checked, progress
  without value). Sharing sensitivity bit 64 hashes the
  pseudo signature into the style sharing key.
- **Invalidation**: `set_input_state` / `set_select_state`
  / `setCustomValidity` push the overlay and mark the
  document mutated, so value/attribute/programmatic
  changes restyle synchronously on the next style read.
  Pattern/select overlay fields (Boa RegExp, live
  selection) refresh before `getComputedStyle`,
  `matches`/`closest`, and `querySelector(All)` reads.
- **getComputedStyle completion**: 31 → 88 entries — all
  72 modeled properties with camelCase accessors, derived
  per-side border widths, margin/padding shorthand
  serialization from longhands, cursor (unmodeled, reads
  ""). Custom properties resolve via
  `getPropertyValue('--name')` (case-sensitive) and appear
  in `length` / `item()` / `cssText`. Pseudo-element
  argument validated against real pseudo names
  (`SyntaxError` otherwise, Chrome behavior); valid
  pseudos return the honest empty declaration (no pseudo
  style computed — recorded).

## 2. Audit findings (from code, before building)

- M237 deferred `:valid`/`:invalid` explicitly: style
  engine had no live value state. Sibling pseudos were
  all absent (unknown pseudo-class parse error).
- getComputedStyle exposed 31 of 72 modeled properties;
  `getPropertyValue` already resolved any modeled name,
  but custom properties returned "" and were absent from
  length/item/cssText; pseudo argument accepted anything
  and returned empty.

## 3. Stale pins / deviations

- Color serialization in computed style is hex
  (`#ff0000`), pre-existing; gate pins actual behavior.
- Pattern-only-invalid control matches `:valid` until
  script touches it or a style/selector read refreshes
  the pattern flag (no regex engine in veyra-dom).
- URL typeMismatch in the selector path is scheme +
  non-empty remainder (veyra-dom cannot depend on
  veyra-core's URL parser); M237 JS check stays stricter
  and remains the `ValidityState` source.
- `:required` on input types where required does not
  apply (hidden/submit/range/color/…) does not match.
- Pseudo-element computed style still empty (honest).

## 4. Gate

8-check CDP + BiDi twins (`playwright-m252-valid-computed`,
`puppeteer-m252-valid-computed-bidi`): restyle on value
set, form/fieldset aggregation + barred, email/pattern/
number agreement, checkbox/radio/select/custom, sibling
pseudos, user-invalid via submit attempt (programmatic
set excluded), computed completion, pseudo validation +
attribute restyle. Negctl M251 binary majority fail.
M242–M251 gates in the chain.

## 5. Suites

Full sequential chain `run-all-m252.sh` (drivers copied,
every `L=` updated first): battery x4 + TND, fuzz, M11,
regressions, raw, Gate3, jscompat. Numbers in §6 after
the chain lands.

## 6. Numbers

- Gate: CDP 8/8, BiDi 8/8; negctl (M251 `52782b0d`) 0/8.
  M242-M251 gates all green in chain.
- Battery: default 2169/0 (+3 validity unit tests),
  nodefault 2169/0, stub 89/0, realtext 2189/2 as-run
  (m18 microbenchmark + measurer counters, timing
  flakes; isolated rerun 2/2), TND 104/47 canonical,
  fuzz 2000/0, M11 hashes unmoved.
- Regressions 446/450 as-run: 2 modern-probe external
  timeouts (known), first-use known-fast 51.0ms vs 50ms
  pin under load (isolated 47.8, then 43.4; M251 negctl
  same-machine 45.1 — no M252 regression, pin unmoved),
  popup-filechooser check 5 — REAL regression found and
  fixed: `mark_mutated` from control-state writes broke
  popup-from-iframe; now generation-bump only
  (`bump_style_generation`), isolated 8/8, M252 gate
  still 8/8 both paths. Effective 448/450 with the 2
  external probes outstanding.
- Raw 17/17, Gate 3 23/23, jscompat 149/149/6.
- Binary shas (final, post-fix): debug `1cf8ae39`,
  release `cfb73f1a`; pre/post-battery stable in chain
  (pre-fix pair).

## 7. Parent verdict

Parent-verified 2026-12-27. Gate CDP 8/8 parent rerun,
BiDi 8/8, negctl M251 0/8, M242-M251 gates green;
battery 2169/0 default+nodefault, stub 89/0, realtext
effective 2191/0 (2 timing flakes isolated green), TND
104/47 canonical, fuzz 2000/0, M11 unmoved; regressions
446/450 as-run, effective 448/450 (popup regression
found+fixed generation-bump, isolated 8/8; first-use
51.0 ms under load, isolated 43.4, negctl same-machine
45.1 — load not regression, pin unmoved; 2 modern-probe
external timeouts); raw 17/17, Gate3 23/23, jscompat
149/149/6; debug 1cf8ae39. Verdict: DONE.
