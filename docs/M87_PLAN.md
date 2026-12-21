# M87 Plan — `calc()` + `CSS.supports` (Tier 1)

Milestone 8 of the finish-everything chain (El 2026-11-13 05:00; M79 PARKED, Bab IV EXCLUDED).
Parent audit: fresh, 2026-11-16, from the repo.

## §0. Decisions, in order — resolve FIRST, report in eval §1

### §0.1 Three integration points, not one

`calc()` touches the style pipeline in three places, and all
three are required — a calc that only parses is still dead:

1. **Validate** (`properties.rs:964` `validate_value`): today a
   `Function("calc", …)` is NOT a length value
   (`properties.rs:847`: only `Length(..)` / `Percentage(_)` /
   `Number(0)` pass), so `width: calc(…)` is DROPPED by the
   cascade before it ever reaches layout. M87 makes
   `validate_value` accept a well-formed calc for every
   property whose validator accepts lengths.
2. **Resolve** (`veyra-layout/src/lengths.rs:176`
   `resolve_length`): the ONLY place a `%` can get its base
   (the `pct_base` arg, known only at layout time), so calc
   evaluation lives here — NOT at computed-value time in
   `computed.rs` (no base there) and NOT at parse time (same
   reason). `resolve_font_size` calls `resolve_length`, so
   `font-size: calc(…)` works for free.
3. **Serialize** (`value.rs` `to_css`): the generic
   `Function` arm joins args with `", "` — `calc(100% -
   20px)` would re-serialize as `calc(100%, -, 20px)`.
   `window.getComputedStyle` returns values via `to_css`
   (`inner_text.rs:76/108`), so M87 special-cases calc in
   `to_css` (space-joined, operators as-is).

### §0.2 Parse already works — verify, don't rebuild

`calc(100% - 20px)` parses TODAY into
`Function("calc", [Percentage(100), Keyword("-"),
Length(20, Px)])` via the generic function collector
(`value.rs` `parse_component`); nesting works the same
way. No parser change is expected — the plan's first
verification step is a test proving this shape. One
accidental gift: the tokenizer reads `-20px` as a SIGNED
length, so `calc(100%-20px)` and `calc(100% -20px)`
parse as two terms with NO operator — invalid, which is
exactly what the spec demands (whitespace required
around `+`/`-`). Assert it in a test, don't "fix" it.

### §0.3 The evaluator is pure Rust, shared by validate + resolve

One pure-Rust module (new file, e.g.
`crates/veyra-css/src/calc.rs`, plain `#[test]`s, no Boa):
parse the `Function("calc", …)` arg list into terms and
operators, evaluate with `+`/`-`/`*`/`/` precedence and
parentheses (nested `calc()` recurses). Type rules (CSS
Values 4): `+`/`-` require both sides
`<length-percentage>`; `*` requires one side `<number>`;
`/` requires the right side `<number>` (and non-zero —
division by zero is invalid); result type is
`<length-percentage>` if any `%` is involved, else
`<length>`. Evaluation needs a context (font size, root
font size, viewport, `pct_base`) — the same signature
`resolve_length` already takes — so validate calls the
TYPE-CHECKER only (no context needed), resolve calls the
FULL evaluator. A negative result behaves exactly like a
negative plain length does today (whatever the current
clamp behaviour is — M87 invents no new clamping).

### §0.4 `CSS.supports` — two forms, no condition grammar

No `CSS` global exists at all (only a fetch error message
mentions "supports"). M87 installs a plain `CSS` object on
the global (next to the other globals in `install_globals`,
same pattern as M83/M84):
- `CSS.supports(property, value)`: `PropertyId::from_name`
  (`properties.rs:34`) maps the name (unknown name →
  `false`); the value is parsed with `CssValue::parse` and
  checked with `validate_value`. This is the probe's form:
  `CSS.supports('width', 'calc(1px + 1px)')` must be
  `true`.
- `CSS.supports("(prop: value)")`: the one-argument form
  supports EXACTLY one parenthesised declaration; anything
  else (`and`/`or`/`not`, nested conditions, `@supports`
  at-rules in stylesheets) returns `false` — documented,
  Tier 2.
- NOT in M87: `CSS.escape`, `CSS.supports` condition
  grammar, `@supports` at-rule handling in stylesheets.

### §0.5 Tier 1 floor (hard)

- `calc()` in every property flowing through
  `resolve_length` / `resolve_length_or_auto` (width,
  height, margins, paddings, offsets, borders, gaps,
  font-size, …) + `validate_value` acceptance for those
  properties + `to_css` calc serialization.
- `CSS.supports` per §0.4.

NOT in M87 (Tier 2+, listed explicitly): `min()` /
`max()` / `clamp()` (separate functions, not calc);
calc in grid track sizing (`grid.rs:84` matches
`CssValue::Length` directly — calc tracks need their own
work); calc in `flex-basis` shorthand expansion
(`properties.rs:616` matches `Length`/`Percentage`
directly); calc inside color functions; `CSS.escape`;
`@supports` at-rules; full `supports()` condition
grammar.

## §1. Scope: Tier 1 floor (hard)

- `calc()` evaluation per §0.3, wired into
  `validate_value` + `resolve_length` + `to_css`.
- `CSS` global with `supports` per §0.4.
- Pure-Rust `#[test]`s for the evaluator/type-checker
  (precedence, nesting, `%` mixing, `*`/`/` number
  rules, division by zero, the whitespace accident
  from §0.2, negative results).

NOT in M87: everything in §0.5's NOT list; no layout/
paint changes beyond `resolve_length`; no new crates.

## §2. Gates

`cdp-calc.mjs` (`crates/veyra-devtools/tests/client/`) +
`puppeteer-calc-bidi.mjs`
(`crates/veyra-bidi/tests/client/`), local fixtures only.

| Group | What |
| --- | --- |
| 1 | presence: `typeof CSS === 'object'`, `typeof CSS.supports === 'function'` |
| 2 | supports: `CSS.supports('width', 'calc(1px + 1px)')` true (the M71 probe form); `CSS.supports('width', 'calc(100% - 20px)')` true; `CSS.supports('width', 'calc(1px +)')` false; `CSS.supports('width', 'banana')` false; `CSS.supports('nosuchprop', '1px')` false; `CSS.supports('width', '10px')` true (no regression); `CSS.supports('(width: calc(1px + 1px))')` true; `CSS.supports('(width: banana)')` false; `CSS.supports('width: 10px')` false (bare declaration, no parens — one-arg form requires them) |
| 3 | layout: fixture container 200px wide, child `width: calc(100% - 20px)` → `getBoundingClientRect().width` 180; child `width: calc(50% + 10px)` → 110; `margin-left: calc(10px * 2)` → 20 (via rect x); `font-size: calc(16px / 2)` → computed 8px |
| 4 | serialization: `getComputedStyle(el).width` for a calc width returns `calc(100% - 20px)` (space-joined, no commas) |
| 5 | invalid calc is dropped: `width: calc(100% - )` / `width: calc(1px / 0)` / `width: calc(10px * 1px)` → falls back (rect width ≠ the calc value; assert it equals the no-calc fallback, e.g. `auto` block width = container width) |

## §3. Tests

- Pure-Rust `#[test]`s in the new calc module (§0.3).
- `crates/veyra-js/tests/calc.rs`: Boa-runtime tests
  (supports forms, calc layout via `getBoundingClientRect`,
  serialization, invalid-calc fallback).
- Grep both M81-lesson places for stale calc/CSS-absence
  tests before and after the build (the M71 probe
  checklist expects `no-CSS.supports` today — the probe
  scripts themselves are NOT edited; their checklist line
  flips inside the regression run).

## §4. Verification baselines (M86 PARENT numbers — do NOT copy older ones)

Battery: default **1360**, real-text **1380**, no-default
**1360**, stub **45**, TND **70/47**, M11 ✓✓, fuzz
**2000/2000** (slowest 10,316 µs). Regressions baseline
**87 → 89** (two new gate scripts join the glob
automatically — verify the count). Raw **9/9**, Gate 3
**23/23**. Probes **11/11** both drivers.
Cross-check: new tests × 3 phases must close exactly
against the M86 sum (1360+1380+1360+45+70 = **4215/47**).

Eval: `docs/CALC_EVALUATION.md` (§§1–6 builder, §7 "[Parent fills in.]").

## §5. Driver + workflow rules (standing)

- Copy ALL FOUR drivers from `~/workspace/m86-logs-v/` into
  `~/workspace/m87-logs/` and update the hardcoded `L=` in EVERY one
  FIRST, then diff all of them against the previous milestone's before the
  first run (M80 lesson — a driver once overwrote the previous
  milestone's logs).
- Build the binary, not just the libraries (`cargo build --offline`, debug +
  release) before gates. Suites run SEQUENTIALLY; never a second full cargo
  run beside a live one. Each `muse.exec` is a fresh shell: prefix
  `export PATH="$HOME/.cargo/bin:$PATH"` AND `cd ~/workspace/veyra`.
- Gate scripts do NOT rebuild the binary. Gates run on an IDLE VM.
- Brevity guard: ALL long output to log files in `~/workspace/m87-logs/`;
  report back in ONE concise message: files changed, unit/gate/battery/
  regression/raw/Gate 3 numbers, deviations, open items. No pasted logs.
