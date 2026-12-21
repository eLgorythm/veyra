# M87 Evaluation — `calc()` + `CSS.supports` (Tier 1)

Milestone 8 of the finish-everything chain (El 2026-11-13 05:00; M79 PARKED, Bab IV EXCLUDED).
Plan: `docs/M87_PLAN.md`. Builder: subagent, 2026-11-16. §7: parent (independent verification).

## §1. §0 decisions — what was built, and what changed

### §0.1 Three integration points, not one — built as planned

- **Validate** (`veyra-style/src/properties.rs`): one arm in
  `is_length_or_pct` — a well-formed calc is a
  `<length-percentage>` — admits calc for every property whose
  validator accepts lengths (Width/Height, margins, paddings,
  offsets, LineHeight, TransformOrigin, FontSize, gaps, radii,
  grid `minmax` args). `border_width_value` got its own arm:
  calc is a border width ONLY when its type is pure `<length>`
  — border widths never accept percentages, and
  `border_width()` resolves with `pct_base: None`, so a `%`
  calc would silently resolve to 0; validation rejects it
  instead.
- **Resolve** (`veyra-layout/src/lengths.rs`): one arm in
  `resolve_length` — the ONLY place a `%` gets its base, so
  the same context flows to every caller (widths, margins,
  `font-size` via `resolve_font_size`, flex, grid gaps,
  borders, and `translate()` in `veyra-paint`, which resolves
  through `resolve_length` too). An invalid calc returns
  `None`, exactly like any unresolvable value.
- **Serialize** (`veyra-css/src/value.rs`): the `to_css`
  `Function` arm space-joins `calc()` args
  (`calc(100% - 20px)`, not `calc(100%, -, 20px)`); every
  other function keeps the `", "` join.

### §0.2 Parse already works — verified, AND one real gap found

The parent's §0.2 claim holds: `calc(100% - 20px)` parses
today into `Function("calc", [Percentage(100),
Keyword("-"), Length(20, Px)])`, and the whitespace accident
is real — `calc(100%-20px)` parses as two terms with NO
operator (the tokenizer reads `-20px` as a signed length)
and is invalid, exactly as the spec's whitespace rule
demands. Both are asserted in `calc.rs` tests.

But the plan's "verify, don't rebuild" missed one thing:
the parser's `Function` arm depth-counted parens and
SWALLOWED them, so `calc((10px + 5px) * 2)` parsed
identically to `calc(10px + 5px * 2)` — 20 instead of 30.
Fix: a new `CssValue::Group(Vec<CssValue>)` variant, and
the `Function` arm now recurses through a `collect_args`
helper that keeps bare `(`…`)` as a `Group`. Ripple, all
checked and armed: `computed.rs` `feed_value` (tag 14 —
`calc((10px + 5px) * 2)` and `calc(10px + 5px * 2)` must
not share a style-sharing cache key), `resolve_var` in
BOTH copies (a `var()` inside a calc group must resolve —
without the arm the Group fell through to the `other`
wildcard and was cloned with the var still inside, which
`eval_calc` then rejects), `audit.rs` `heap_of_value`
(Group counts like a List; it had a `_ => (0, 0)` wildcard).
`parse_rgb_args` / `parse_hsl_args` reject Group args via
`component_number` → conservative-correct for
`rgb((255), …)`.

### §0.3 The evaluator is pure Rust, shared by validate + resolve — built as planned

New module `crates/veyra-css/src/calc.rs` (534 lines, 11
plain `#[test]`s, no Boa, no I/O), exported from
`veyra-css/src/lib.rs`. Context is plain f32s
(`CalcContext { font_size, root_font_size,
viewport_width, viewport_height, pct_base }`) —
`LayoutSize` lives in `veyra-layout`, `veyra-css` has no
deps. Type lattice: Number | Length | Percentage |
LengthPercentage (`<percentage>` collapsed into
`<length-percentage>` — the distinction never changes
validity). Rules per CSS Values 4: `+`/`-` need both sides
`<length-percentage>`; `*` needs one side `<number>`; `/`
needs RHS `<number>` non-zero; result is
`<length-percentage>` if any `%` is involved. Evaluation
keeps a `(px_part, pct_part)` pair until the end; final =
px + pct/100 × pct_base (`None` if `pct_base` is missing
and pct ≠ 0 — never silently 0). Negative results are
returned as-is (no new clamping — callers already `.max(0.0)`
where the spec wants it). Two entry points share ONE
parser, so validation and layout can never disagree:
`calc_type` (type-check only) and `eval_calc` (full
evaluation).

Two evaluator bugs found by the module's own tests and
fixed in-tree (not plan deviations — the plan never
specified the parser's internals): (a) `parse_sum` had no
`(Num, Num)` arm, so a pure-number sub-expression
(`calc(10px * (2 + 3))`) failed; (b) `parse_product`
scaled a length by a number regardless of the operator,
so `calc(2 / 10px)` would have evaluated to 20px instead
of failing — the guarded `/` arm was unreachable. Both
fixed; both cases now have tests.

Judgment call, recorded: `calc(0)` / `calc(2)` is NOT a
length — the unitless-zero exception applies to `<number>`
tokens, not to calc results (type-based reading of CSS
Values 4; not verified against a browser — see §6.5).

### §0.4 `CSS.supports` — two forms, no condition grammar — built as planned

New module `crates/veyra-js/src/css_bindings.rs` (217
lines), own `install_css`, called from `install_globals`
after `crypto` and before `xhr`; the install-order comment
updated (`blob` + `abort` first, then `url_search_params`,
`form_data`, `file_reader`, `crypto`, `css`, `xhr`, `ws`,
`fetch` last). The `CSS` object is built fresh per runtime
— no statics, no `OnceLock`. The logic is pure functions
over strings (`css_supports_property_value` /
`css_supports_condition`, 2 pure-Rust `#[test]`s), so it
is unit-tested without Boa; the binding coerces arguments
and never throws (a missing argument reads as `""` →
`false`).

- Two-arg form: `PropertyId::from_name` (unknown → false,
  via `validate_value`'s `Unknown` arm) + `CssValue::parse`
  + `validate_value`. Custom `--x` validates any value.
- One-arg form: exactly one parenthesised declaration —
  `strip_outer_parens` requires the first `(` to match the
  LAST `)` (rejects `(a)(b)` and `((a))`), a top-level
  `and`/`or`/`not` scan rejects combinators, then split on
  the first `:` and reuse the two-arg form. A bare
  `width: 10px` without parens → false.

### §0.5 Tier 1 floor (hard) — kept

No `min()`/`max()`/`clamp()`, no calc in grid track sizing
(`parse_track` still matches `CssValue::Length` directly),
no calc in `flex-basis` shorthand, no calc in colors,
no `CSS.escape`, no `@supports` at-rules, no full
`supports()` condition grammar. All still Tier 2 (§5).

## §2. Deviations from the plan

Three plan assumptions were wrong about Veyra's own
runtime, all found by reading the code the plan cited,
plus the §0.2 Group gap above. None changes the shipped
surface — each deviation changes HOW the plan's assertion
is proven, not WHAT is proven.

### §2.1 The bare `BoaRuntime` has NO layout hook — plan §3 is wrong

The plan's "`crates/veyra-js/tests/calc.rs`: calc layout
via `getBoundingClientRect`" is NOT possible:
`getBoundingClientRect()` throws `TypeError` in `veyra-js`
tests (proven by `raf_rect.rs` + `element_global.rs:402-412`
`range_rects_no_hook_throw`), and `getComputedStyle` throws
too ("requires a layout engine (no style hook
installed)", `bindings.rs`). So `tests/calc.rs` (4 tests)
covers ONLY the `CSS.supports` API. Layout assertions
(rect widths), `getComputedStyle` serialization, and the
invalid-calc fallback live ONLY in the two gates (plan §2
groups 3–5), over the real Engine. Rust-level coverage of
the same paths: `calc.rs` (evaluation), `value.rs`
(serialization), `properties.rs` (validation),
`lengths.rs` (resolution).

### §2.2 `font-size: calc(16px / 2)` → "computed 8px" is not assertable via `getComputedStyle` — plan §2 group 3 is wrong as written

Veyra's computed style stores the DECLARED value
(`computed_prop_string` → `to_css` of the stored value):
`font-size: 2em` also serializes as `"2em"`, not a
resolved px. So `getComputedStyle(d).fontSize` for the
calc font-size is `"calc(16px / 2)"` (asserted in group 4).
The 8px resolution is proven through layout instead: the
same element's `width: calc(2em + 0px)` resolves to 16
iff its font-size resolved to 8 (32 if it fell back to
the 16px medium initial). The Rust-level proof is
`lengths.rs::calc_resolution` (`resolve_font_size` → 8.0).

### §2.3 `getComputedStyle(el).width` does not exist — plan §2 group 4 is wrong as written

Veyra's computed-style object exposes camelCase accessors
for only 7 driver-read properties (`COMPUTED_CAMEL_PROPS`:
display, visibility, cursor, transform, opacity,
borderLeftWidth, borderTopWidth) — there is NO `width` /
`fontSize` accessor, so `.width` is `undefined`. The
gates assert via `getPropertyValue('width')` /
`getPropertyValue('font-size')`, the any-property path,
which serializes through the same `to_css`. The `width` /
`fontSize` accessors were deliberately NOT added: the
7-property list is an M37 design (driver-read only), and
expanding it is a separate decision, not part of M87's
serialization proof.

### §2.4 Unbalanced / extra parens are tolerated — pre-existing parser leniency, documented not fixed

`calc((10px + 5px)` (missing close) and `calc(10px +
5px))` (extra close) both evaluate to 15. Per CSS Syntax,
EOF closes open constructs, and the OLD depth-counting
parser behaved identically — this is not a calc rule and
not a regression. Fixing the leniency would change
`rgb()` / `var()` parsing too, out of scope.

## §3. Tests

- Pure-Rust `#[test]`s in `crates/veyra-css/src/calc.rs`
  (11 tests): parse shape (terms + operator keywords),
  the whitespace accident (`calc(100%-20px)` invalid),
  add/subtract with `%` base, `%` without base is
  unresolvable (not 0), `*`/`/` number rules (incl.
  `calc(2 / 10px)` invalid), precedence + grouping
  (`(10px + 5px) * 2` = 30, nested `calc()`), unary
  minus / single term, em/rem/vw/vh/in units, syntax
  errors (empty, trailing operator, two terms with no
  operator, unbalanced — tolerated per §2.4), type errors
  (`calc(0)`, `calc(10px + 0)`, unknown unit, `min()`),
  type-check `Length` vs `LengthPercentage`.
- `value.rs` `groups_and_calc_serialization` (1 test):
  Group survives parsing, calc serializes space-joined,
  `translate()` stays comma-joined.
- `properties.rs` `validation_calc` (1 test): calc
  validates for Width / MarginLeft / FontSize / LineHeight
  / BorderWidth, drops for `calc(1px +)`,
  `calc(10px * 1px)`, `calc(1px / 0)`, `calc(100%-20px)`;
  border-width rejects `%` calc; `calc(1fr + 10px)` invalid.
- `lengths.rs` `calc_resolution` (1 test): `resolve_length`
  for `calc(100% - 20px)` / `calc(50% + 10px)` /
  `calc(10px * 2)` / `calc((10px + 5px) * 2)` /
  `calc(2em + 10px)`, `%` without base → `None`, invalid
  calcs → `None`, `resolve_font_size` for
  `calc(16px / 2)` → 8.0.
- `css_bindings.rs` pure tests (2 tests): two-arg form
  (incl. `WIDTH` case-insensitivity, `--x`, `1fr`
  rejection, border-width `%` rejection) and one-arg form
  (incl. `(a)(b)`, `((a))`, unbalanced, `and`/`or`/`not`,
  bare declaration).
- `crates/veyra-js/tests/calc.rs` (4 Boa tests): presence
  (`typeof CSS` / `typeof CSS.supports`), two-arg form
  (incl. the M71 probe form), one-arg form, missing args
  never throw.
- Gates: `cdp-calc.mjs` + `puppeteer-calc-bidi.mjs`, 20
  `eq(` calls each, 5 `evaluate` payloads each, bodies
  identical (verified by script). Groups: (1) 2, (2) 9,
  (3) 4, (4) 2, (5) 3.
- Stale-assertion grep (M81 lesson): no stale calc/CSS
  absence tests in Rust tests or gate scripts — only the
  M71 probe checklist entry
  (`CSS.supports('width','calc(1px + 1px)')`), which is
  diagnostic and NOT edited; it flips inside the
  regression run.

## §4. Verification (builder runs, `~/workspace/m87-logs/`)

Builds: `cargo build --offline` debug + release, both exit
0 (first build: debug 49.17 s, release 2 m 32 s; rebuild
after two warning fixes: debug 17.44 s, release 2 m 29 s,
zero warnings — the first build had 2 warnings, both mine:
a dead `Val::is_number` helper and an unneeded `mut` in
`css_bindings.rs`; both removed). Unit: `veyra-css`
**41/41** (29 old + 11 calc + 1 groups), `veyra-style`
**65/65** (64 + 1 validation), `veyra-layout` **125/125**
(124 + 1 resolution), `veyra-js --lib` **141/141** (139 + 2
css_bindings), `veyra-js --test calc` **4/4**.

Gate 1: `cdp-calc.mjs` **20/20 + ALL OK**,
`puppeteer-calc-bidi.mjs` **20/20 + ALL OK**. The CDP
gate's first run was 18/20 — group 4 failed on
`getComputedStyle(a).width` being `undefined`, which is
how §2.3 was found; both gates were changed to
`getPropertyValue` and both re-ran green.

Battery (05:42:53–06:10:05 UTC, ~27 min): default
**1380/0**, real-text **1399/1**, no-default **1380/0**,
stub **45/0**, true-no-default **70/47** (exit 101,
expected), M11 ✓✓ (`m11_style_hashes_unchanged` +
`m11_geometry_hashes_unchanged`), fuzz **2000/2000**, 0
panics, slowest 11,061 µs. Cross-check:
1380+1400+1380+45+70 = **4275/47** = M86 4215/47 + 60
(20 new tests × 3 phases — exactly as expected). The
real-text 1 failure is the KNOWN flake
`m12_probe_layouts_stay_out_of_phases` (standing list);
it passes in isolation (`cargo test --features real-text
-p veyra-layout --lib m12_probe_layouts_stay_out_of_phases`,
1/1 in 0.01 s, log `m12-flake-isolated-rerun.log`), so
real-text is effectively 1400/0. The TND failure set is
byte-identical to M86 (diff empty, 47 lines).

Regressions: **89/89, fail=0** — CLEAN. The suite grew
87 → 89 as planned (the two new calc gates are in the
glob and both print ALL OK in-run). No other script
failed — no Wikipedia flake this run.

Raw: **9/9** (`RAW: pass=9 fail=0`). Gate 3: **23/23**
(`GATE3: pass=23 fail=0`).

Probes: **11/11** `firstFailure: null` both drivers (11
site lines each); checklist
`"CSS.supports('width','calc(1px + 1px)')":"true"` both
drivers (was the M71 absence — the line flipped inside
the regression run; the probe scripts were NOT edited).

## §5. What was NOT done (plan §1, explicit)

- `min()` / `max()` / `clamp()` — `calc()` terms only;
  `eval_calc` rejects them as non-calc terms.
- Calc in grid track sizing — `parse_track` still matches
  `CssValue::Length` directly; validation now ACCEPTS a
  calc track (via `is_length_or_pct`), but
  `parse_track_list` silently SKIPS it (the same drop a
  `fit-content()` track gets today). A track arm is Tier 2.
- Calc in `flex-basis` shorthand (`properties.rs:616`),
  calc in colors, `CSS.escape`, `@supports` at-rules, full
  `supports()` condition grammar.
- `width` / `fontSize` camelCase accessors on the
  `getComputedStyle` object — deliberately not added (§2.3).

## §6. Open items / follow-ups

1. **BiDi `script.callFunction` rejects object arguments**
   (pre-existing, M86 §6.1 — NOT a calc gap): gates inline
   all values as literals, so both gates' assertion bodies
   are identical. Needs its own milestone.
2. **Grid track calc** (see §5): validation accepts, layout
   silently drops the track. Needs the `parse_track` arm.
3. **`getComputedStyle` camelCase surface is 7 properties
   only** (M37 design): `.width` / `.fontSize` / most
   properties are `undefined` via property access;
   `getPropertyValue(name)` works for any name. Expanding
   the list is a separate decision.
4. **Unbalanced-paren leniency** (§2.4): pre-existing parser
   tolerance, shared with `rgb()` / `var()`.
5. **`calc(0)` is not a length** (§0.3 judgment call):
   type-based reading of CSS Values 4, NOT verified against
   a browser. If Chrome/Firefox accept `calc(0)` as a
   length, the rule needs revisiting.
6. **`has_top_level_combinator` corner**: `(font-family:
   and)` returns false — the word `and` is rejected as a
   combinator, though `and` is a valid (if pathological)
   font-family name. Documented; no gate covers it.
7. **No `DOMException` constructor** (standing since
   M83/M84) — nothing in M87 needed one.
8. **`translate(calc(...))` works for free** via
   `resolve_length` in `veyra-paint` (validate + resolve
   both flow through the same choke points) but is NOT
   gate-tested — only unit-covered. A gate case belongs in
   a later milestone if transform-calc is claimed.

## §7. [Parent fills in.]

Parent verification, own runs, final tree,
`~/workspace/m87-logs-v/` (06:26–06:53 UTC, 2026-11-16;
battery ~9.5 min, regressions ~9 min, raw+Gate 3 ~4 min).
No VM restart during the parent run.

### §7.1 Numbers — all builder claims reproduce

- Builds: `cargo build --offline` debug + release, both
  exit 0.
- Unit: css **41/41**, style **65/65**, layout **125/125**,
  js lib **141/141**, calc **4/4** — 20 new tests, as
  claimed.
- Gate 1 (own runs): CDP **20/20 + ALL OK**, BiDi **20/20 +
  ALL OK**; the 20 `eq(` bodies are byte-identical between
  the two gates (balanced-paren whitespace-normalized
  comparison — the same check M86 used).
- Battery: default **1380/0**, real-text **1400/0**,
  no-default **1380/0**, stub **45/0**, TND **70/47**,
  M11 ✓✓, fuzz **2000/2000** (0 panics, slowest 10,128
  µs). Cross-check: 1380+1400+1380+45+70 = **4275/47** =
  M86 4215/47 + 60 (20 new tests × 3 phases) — closes
  exactly. The TND failure set is byte-identical to M86
  (diff empty, 47 lines).
- **The builder's real-text flake did NOT reproduce here:**
  real-text was a clean 1400/0 in the parent run, so no
  isolated re-run was needed. `m12_probe_layouts_stay_out_of_phases`
  stays on the standing flake list.
- Regressions: **89/89, fail=0** — clean. Raw **9/9**,
  Gate 3 **23/23**.
- Probes: M71 modern probe **11/11 `firstFailure: null`**
  both drivers (read from the parent's own regression
  logs); checklist
  `"CSS.supports('width','calc(1px + 1px)')":"true"` on
  BOTH drivers. (The older `playwright-probe.mjs` log
  shows a Wikipedia screenshot timeout again — the script
  still exits 0 and the tally is 89/89; diagnostic only,
  same as before, not an M87 item.)

### §7.2 Deviations §2.1–§2.3 — the builder is right, the plan was wrong

All three were verified against the code the eval cites,
not taken on trust:

- `getBoundingClientRect` throws in a bare `BoaRuntime`
  ("requires a layout engine (no layout hook
  installed)", `bindings.rs:2882`); `getComputedStyle`
  throws the same way (`bindings.rs:7663`); the range
  rect tests at `element_global.rs:402-412` assert the
  TypeError. Plan §3's "calc layout via
  `getBoundingClientRect`" in `tests/calc.rs` was never
  possible — gates-only layout coverage is the correct
  shape, and the gate groups 3–5 were read in full and
  assert exactly what the plan wanted (180/110/20/16
  rects, `getPropertyValue` serialization, 200/200/200
  fallback).
- `COMPUTED_CAMEL_PROPS` is exactly 7 properties
  (`bindings.rs:3667-3675`) — no `width` / `fontSize`
  accessor exists, so plan §2 group 4 as written was
  unassertable. The `getPropertyValue` substitution
  serializes through the same `to_css` and is the right
  proof; deliberately not expanding the 7-property list
  is the right call.
- The font-size proof via `width: calc(2em)` → 16
  (16 iff font-size resolved to 8, 32 if it fell back)
  plus `lengths.rs::calc_resolution`
  (`resolve_font_size` → 8.0) is a correct substitute
  for the unassertable "computed 8px".

### §7.3 The Group gap is real — and one eval analogy is wrong

The §0.2 paren-swallowing gap was verified: the new
`CssValue::Group` variant (`value.rs:99-102`) exists,
`collect_args` keeps bare parens as Groups
(`value.rs:211-228`), and every ripple arm the eval
names is in the code — `resolve_var` in both copies
(`computed.rs:228-236` and `:326-332`), `feed_value`
(tag 14, `computed.rs:619`), `audit.rs:421`, and the
`to_css` Group arm. The evaluator was read in full
(`calc.rs:89-260`): `parse_sum`/`parse_product`/
`parse_unary` implement the stated type rules, the
`/ by a length` arm is guarded (the fixed bug (b) is
visible in the code), `%` without a base returns `None`
— never silently 0 — and a bare-number result returns
`None`. The `calc(0)`-is-not-a-length judgment call
stays unverified against a browser (§6.5) and is NOT
claimed as spec-fact here.

**Correction to eval §5 (grid tracks):** the "same drop
a `fit-content()` track gets today" analogy is wrong.
`fit-content()` is dropped at the CASCADE like calc
was — it never reaches `parse_track_list`. The actual
skip precedent inside `parse_track_list` is
`minmax(1fr, …)` (`grid.rs:98-100`, returns `None`)
and a bad `repeat()` (`grid.rs:135-139`,
`unwrap_or_default` → empty → skip). The behaviour
change from M87 is real and should be stated plainly:
pre-M87, a calc grid track dropped the WHOLE
`grid-template-columns` declaration; post-M87 the
declaration survives and only the calc track is
silently skipped, sibling tracks kept. Both are wrong
against the spec; the new mode at least preserves the
other tracks. The `parse_track` arm stays Tier 2.

### §7.4 The rest of the wiring, verified by reading

- `css_bindings.rs`: pure string functions, never
  throws, missing args read as `""` → `false`;
  `install_css` at `bindings.rs:7237`, after crypto,
  before xhr, order comment updated; `CSS` object built
  fresh per runtime — no statics, no `OnceLock`.
- `to_css`: calc space-joins, everything else keeps
  `", "` (`value.rs`); `Group` serializes as
  `"(…)"` space-joined.
- `border_width_value`: calc accepted ONLY when its
  type is pure `<length>` (`properties.rs:801-807`) —
  the `%`-would-silently-resolve-to-0 trap the eval
  names is genuinely closed by this arm, not by
  convention.
- `resolve_length`: the calc arm (`lengths.rs:201-209`)
  passes the full context to `eval_calc` — the only
  place a `%` gets its base, as the plan required.

M87 is DONE. Next: M88 scrolling.
