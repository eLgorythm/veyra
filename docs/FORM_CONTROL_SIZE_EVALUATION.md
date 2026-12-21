# M55 — Intrinsic form-control size Evaluation (§§1–6)

**Status: BUILT — builder verification complete; §7 (parent) pending.
Authorized by El's chain "Lanjutkan semua gap nya"
(2026-11-10 03:34:10 WIB) — M55 is the LAST milestone in that
chain (M50 → M51 → M52 → M53 → M54 → M55).**

## §1 — The gap, and the driver contract

### §1.1 — What was blocked

M38 found unstyled `<input>` = 800×0 and `<textarea>` = 0×0, so
the Playwright driver calls them "not visible" and `fill()`
fails. The parent re-proved it live (audit in `M55_PLAN.md`
§0, debug binary, viewport 800); the builder's Step 0
re-ran the same probe against the current tree first and
reproduced it exactly (see §4.0). The milestone is done when
an unstyled input has a real box and `fill()` works on it —
no explicit size anywhere in the fixture.

### §1.2 — Step 0: probe reproduced, hashes safe

Step 0 ran BEFORE any code change (log
`~/workspace/m55-logs/step0-probe.log`, probe script
`~/workspace/m55-logs/m55-probe-step0.mjs`, a copy of the
parent's `/tmp/m55-probe.mjs`):

| Control | display | rect (x·y·w·h) | matches parent? |
|---|---|---|---|
| `<input type=text>` | inline | 0·12.8·800·0 | yes |
| `<input type=checkbox>` | inline | 0·32·800·0 | yes |
| `<input type=submit value=Go>` | inline | 0·51.2·800·0 | yes |
| `<input type=text size=10>` | inline | 0·89.6·800·0 | yes |
| `<textarea>` (empty) | inline | 0·0·0·0 | yes |
| `<textarea cols=10 rows=3>` | inline | 0·0·0·0 | yes |
| `<select>` (2 options) | inline | 0·57.6·168·19.2 | yes |
| `<button>Btn</button>` | inline-block | 168·57.6·24·19.2 | yes |
| `<button></button>` (empty) | inline-block | 192·70.4·0·0 | yes |

M11-hash fixture check (read from source, then proven by the
green hash tests in §4.4): NONE of the M11 fixtures contains
a form control. Geometry fixtures use `article`/`h2`/`p`/`ul`/
`li`/`div`/`a`/`b` only (`layout.rs:1997`–`2061`); style
fixtures use `div`/`p`/`a`/`nav` only (`computed.rs:891`–
`905`). The UA-sheet change therefore cannot move a hash by
matching — and the hash tests confirm it (§4.4). No STOP was
needed; no hash was touched.

## §2 — Design (what was built, and the load-bearing choices)

### §2.1 — Shape

Three changes, exactly the plan's Tier 1 — no engine or
resource change, no new mechanism, both branches mirror the
`<img>` precedent:

1. **UA sheet** (`computed.rs:89`, `user_agent_stylesheet`):
   `input, textarea, select { display: inline-block; }` and
   `input[type=hidden] { display: none; }`. No UA padding /
   border / margin (out of scope, per plan).
2. **`preferred_widths` branch** (`lengths.rs`): after the
   definite-CSS-width early return, a form-control check
   returns the intrinsic content width + `pad_border` as
   `(min, max)` — same shape as the img branch.
3. **Intrinsic-height branch** (`layout.rs:439` /
   `intrinsic_replaced_height`): generalised to take
   `font_size` + `measurer`; the form-control check runs
   FIRST, before the children early-return (see §2.3).

One shared helper keeps the numbers in ONE place, as the
plan requires: `form_control_intrinsic(node, font_size,
measurer) -> Option<(Option<f32>, f32)>` in `lengths.rs`
(content width — `None` for `<select>`, whose width comes
from its option text — and content height). Both callers use
it, so width and height can never disagree on the defaults
(20 / 2 / 13 / 1-line rules from §0). `attr_count(node, attr,
default)` parses `size`/`cols`/`rows` as counts (≥1,
fractions truncate, invalid/≤0/missing → default).

Veyra's numbers (measured, not Chrome's — see §4.0): with
the engine's fallback measurer, **ch = measure_text("0",
16px) = 8px** and **line-height = 19.2px** at 16px.
Gate 0 pins them with `FixedMeasurer(0.5)` (ch = 8px by
construction); Gates 1–2 pin them live against the debug
binary (the Step 0 probe's exact 24/168 widths prove the
debug binary uses the same 0.5em fallback measurer).

### §2.2 — Choice 1: the helper runs for every node on the preferred-width path — without allocating

`preferred_widths` is hot (called recursively for flex/grid/
inline children), so the helper's tag check uses
`tag_eq_ignore_case` (no allocation) instead of
`to_ascii_lowercase()`. The only allocations on the control
path are the `type` lowercasing and the submit/reset label
`String` — both only for actual `<input>` nodes.

### §2.3 — Choice 2: textarea and select are handled DESPITE having children

The plan put the width branch "in the `children.is_empty()`
arm" — that is only half true, and the builder found it by
reading `build.rs` (`collect_raw_children` turns every text
child, including a textarea's raw text, into a layout child):

- **Textarea with text** (`<textarea>hello</textarea>`) HAS
  a text layout child. If the width branch lived only in the
  empty-children arm, it would measure the text instead of
  `cols`. So the width check sits BEFORE the empty-children
  arm (after the definite-CSS-width return) and fires for
  `input`/`textarea` regardless of children. Gate 0 pins it:
  textarea with text `hello` is still 20ch × 2 lines.
- **Select and textarea heights** likewise run before the
  `!children.is_empty()` early return in
  `intrinsic_replaced_height` (select has option children,
  textarea has text children). A button WITH text is the
  exception: the helper returns `None` for it, so it keeps
  its laid-out content height (unchanged path).
- **Empty button** is the only button case in the helper
  (`node.children.is_empty()` guard inside the helper).

### §2.4 — Choice 3: type handling follows the HTML spec, and the leftovers get the text-like default

`type` defaults to `text` when absent; unknown types behave
as `text` (spec). Checkbox/radio → 13×13. Submit/reset/
button inputs shrink to fit the label (`value`, else
`"Submit"`/`"Reset"`, else the 2ch empty floor).
`type=image` → `None` (follow-up — the resource collector
never fetches its `src`; inventing a size would be fake).
Everything else — `file`, `range`, `color`, date/time, and
unknown types — gets the text-like `size`×ch × 1 line
(Chrome sizes some wider; a follow-up, not a silent zero
box). CSS `width`/`height` still win: both call sites run
after the definite-CSS checks, exactly like the img rule.

### §2.5 — Deviations vs the plan (all honest, none silent)

1. **Select width is the SUM of the option widths, not the
   longest option.** The plan's §3 gloss ("longest-option
   width") is wrong about Veyra's layout: Veyra lays the
   options out inline on one line, so the preferred
   (max-content) width is the sum. Proof: Step 0 probe —
   `"one"` (3ch = 24) + `"longer option text"` (18ch = 144)
   = **168**, exactly the probed select width; the longest
   alone would be 144. The milestone requirement is
   "select keeps its current behaviour" — and the width rule
   itself is untouched by M55. Gate 0 pins 168 with a
   comment recording this; Gates 1–2 assert the same 168
   live. This is a correction to the plan's gloss, not a
   behaviour change.
2. **Width branch placement** (§2.3): before the
   empty-children arm, not inside it — forced by the
   textarea-has-text-children fact. Same rule, wider
   placement; the plan's `select` exclusion is preserved
   (it reports no width from the helper).
3. **Tier 2 did NOT land.** `input[type=image]` needs the
   resource collector to fetch its `src` (`load_images`
   only collects `<img src>`); the select arrow allowance
   has no justifiable number from the measurer (Veyra
   paints no arrow). Both stay named follow-ups (§5).

## §3 — Implementation

### §3.1 — Files changed

| File | Change |
|---|---|
| `crates/veyra-style/src/computed.rs` | UA sheet: `input, textarea, select { display: inline-block; }` + `input[type=hidden] { display: none; }` (2 rules, no other UA change) |
| `crates/veyra-layout/src/lengths.rs` | `attr_count` + `form_control_intrinsic` (shared helper, §2.1); `preferred_widths` calls it after the definite-width return |
| `crates/veyra-layout/src/layout.rs` | `intrinsic_replaced_height` takes `font_size` + `measurer`, checks the helper first (§2.3); 5 new Gate 0 tests in the `tests` module |
| `crates/veyra-devtools/tests/client/playwright-form-size.mjs` | NEW Gate 1 (3 steps) |
| `crates/veyra-devtools/tests/client/cdp-form-size.mjs` | NEW Gate 2 (2 steps) |
| `docs/FORM_CONTROL_SIZE_EVALUATION.md` | This doc (§§1–6; §7 is the parent's) |

No frozen script was changed (only the two NEW scripts were
added — `grep -rn "m55-" crates/` is 0; the newest
timestamps under `tests/client/` are the two new files).
No other crate was touched.

### §3.2 — No debugging sessions

Gate 0 passed 5/5 on the first run, Gate 1 3/3 on the
first run, Gate 2 2/2 on the first run. No test was
weakened, no gate was re-run to green by editing the gate
(except the honest re-run in §4.4, which is a regression
flake, not a gate edit). One compile error during the build
(`attr_count` borrowed a temporary — fixed by binding the
borrow first, `lengths.rs:41`); no engine bug was found.

## §4 — Gates

### §4.0 — Measured constants (the numbers the gates pin)

- **ch = 8px** at 16px: `FixedMeasurer(0.5)` in Gate 0 by
  construction; live in Gates 1–2 via the debug binary's
  fallback measurer (0.5em/char — proven by the Step 0
  probe: `"Btn"` = 24px, options sum = 168px, both exact
  multiples of 8).
- **line-height = 19.2px** at 16px (1.2×, `resolve_line_height`).

### §4.1 — Gate 0: Rust tests — GREEN, 5/5

`cargo test --offline -p veyra-layout --lib m55`
(5 passed, 0 failed — run inline during the build; the
same 5 tests are inside the 115-test layout lib in the
default battery, `battery-default.log`):

- `m55_text_input_intrinsic_size` — unstyled input 160×19.2
  (20ch×1 line); `size=10` → 80×19.2; `size=0`/`size=abc`
  → 160×19.2; checkbox/radio 13×13; submit `value="Go"` →
  16×19.2; submit no value → 48×19.2 (`"Submit"`); reset no
  value → 40×19.2 (`"Reset"`); CSS `width:100px` wins.
- `m55_textarea_intrinsic_size` — 160×38.4 (20ch×2 lines);
  `cols=10 rows=3` → 80×57.6; textarea with text `hello` →
  still 160×38.4 (text does not widen it); CSS `height:50px`
  wins (width stays 160).
- `m55_button_and_select_intrinsic_size` — empty button
  16×19.2 (2ch×1 line, was a zero box); button `"Btn"` →
  24×19.2 (unchanged); select 168×19.2 (sum of options,
  §2.5.1); `select[size=3]` → 168×57.6;
  `select[multiple]` → 168×76.8.
- `m55_hidden_input_has_no_box` — `find_by_node` returns
  `None` for the hidden input, `Some` for its visible
  sibling.
- `m55_ua_sheet_gives_controls_inline_block` — computed
  `display`: `inline-block` for input/textarea/select,
  `none` for `input[type=hidden]`.

### §4.2 — Gate 1: Playwright `playwright-form-size.mjs` — GREEN, 3/3 steps

Log `~/workspace/m55-logs/gate1-form-size.log`:

```
[playwright-form-size] boxes OK
[playwright-form-size] proportions OK
[playwright-form-size] isVisible OK
[playwright-form-size] fill input OK
[playwright-form-size] fill textarea OK
{"ok":true,"steps":3}
```

- Step 1 (boxes): all 20 controls match the exact Veyra
  numbers (same table as Gate 0, plus `display` per
  control) — no explicit size anywhere in the fixture.
- Step 2 (proportions): input wider than tall, textarea
  taller than input at the same width, checkbox square.
- Step 3 (isVisible + fill): `isVisible()` true for
  input/textarea/select/button/checkbox, false for the
  hidden input; **`page.locator('#inp').fill('Elfan')`
  GREEN on the UNSTYLED input** — the M38 failure, end to
  end (before M55 the driver called the 800×0 box "not
  visible" and fill failed). Textarea fill to `"hello
  world"` also green.

### §4.3 — Gate 2: raw CDP `cdp-form-size.mjs` — GREEN, 2/2 steps

Log `~/workspace/m55-logs/gate2-form-size.log`:

```
{"ok":true,"steps":2}
```

- Step 1 (boxes): the same 20-control exact table via
  `Runtime.evaluate` (boxes + `getComputedStyle().display`)
  + the same proportion checks.
- Step 2 (honest fill): `focus()` + one
  `Input.dispatchKeyEvent` keyDown/keyUp pair per
  character of `"Elfan"` — value reads `"Elfan"` afterwards
  and **5 `input` events fired** (one per char). The fill
  is NOT faked by setting `.value` directly.

### §4.4 — Gate 3: battery + regressions + fuzz — GREEN

**Regressions** (loop `~/workspace/m55-logs/run-regressions.sh`,
summary `~/workspace/m55-logs/regressions-summary.log`,
per-script logs `~/workspace/m55-logs/regressions/`):

- Gate 1: **17/17** (16 old + new `playwright-form-size.mjs`).
- Gate 2: **27/27** (26 old + new `cdp-form-size.mjs`).
- BiDi: **4/4** (`puppeteer-contexts-bidi`,
  `puppeteer-test-bidi`, `puppeteer-test-mo`,
  `puppeteer-test-window-events`).
- One loop failure, honestly a flake: `playwright-early-dcl.mjs`
  failed inside the loop with `title readable right after DCL
  goto: ` (empty title). The fixture contains ZERO form
  controls (`grep -c input|textarea|select|button` = 0), so
  the M55 change cannot affect its layout; the isolated
  re-run on the idle VM is green —
  `{"ok":true,"dclMs":3035,"loadMs":3148,"slowCssMs":3000}`
  (log `~/workspace/m55-logs/regressions/playwright-early-dcl-rerun.log`).
  The loop ran 48 scripts back-to-back; the title evaluate
  raced the parse right after the DCL goto resolved. Early-DCL
  itself holds (dclMs < loadMs). Recorded as a timing flake,
  not hidden, not a gate edit.
- Pay-special-attention scripts from the plan:
  `playwright-keyboard.mjs` / `cdp-input-keyboard.mjs`
  green (their fixtures use explicit sizes — CSS still
  wins); `cdp-node-global` / `playwright-dom-mo` green
  (button fixtures unchanged).

**Battery** (single full-workspace runs, sequential, idle
VM — post-M54 baselines: default 1007, real-text 1027,
no-default (M51 sense) 1007, stub 45, paint 36, bidi 42,
devtools 106. M55 adds 5 tests, all in `veyra-layout`
lib):

| Suite | M54 | M55 | Log |
|---|---|---|---|
| default | 1007 | **1012** | `battery-default.log` (1012 passed, 0 failed) |
| real-text | 1027 | **1032** | `battery-realtext.log` (1032 passed, 0 failed) |
| no-default (M51 sense) | 1007 | **1012** | `battery-nodefault.log` (1012 passed, 0 failed) |
| stub | 45 | **45** | `battery-stub.log` (45 passed, 0 failed) |
| paint | 36 | **36** | `battery-default.log` (lib 9 + display_list 17 + raster 10) |
| bidi | 42 | **42** | `battery-default.log` (lib 21 + integration 21) |
| devtools | 106 | **106** | `battery-default.log` (lib 5 + integration 101) |

- **Default 1012/0, real-text 1032/0, no-default 1012/0**
  — exactly the predicted 1007/1027/1007 + 5, zero
  failures in any run. `veyra-layout` lib is 115 tests
  (was 110, +5 M55). No known-flake re-runs were needed
  in the battery (no `m12_probe_layouts_stay_out_of_phases`,
  `measurer_counters_add_up`, or
  `engine_composite_scheduler_refuses_unchanged_frame`
  failure appeared).
- **True no-default 70/47 — unchanged.**
  `cargo test --offline -p veyra-engine-api
  --no-default-features --no-fail-fast`
  (`battery-true-nodefault.log`): 70 passed / 47 failed,
  exactly the M54 baseline; the 47 are the pre-existing
  js-dependent tests with no `cfg` gate (failing with
  `JsError "JavaScript is disabled in this build (feature
  js off)"`); zero of the 47 mention layout/m55/form.
  M55 adds no ungated tests to engine-api (the 5 new tests
  are in `veyra-layout`, which has no js feature).
- **M11 hashes unchanged.**
  `m11_style_hashes_unchanged` (`-p veyra-style --lib`): 1
  passed — style `0x6a9085a8656cf962` ✓.
  `m11_geometry_hashes_unchanged` (`-p veyra-layout
  --lib`): 1 passed — all six geometry hashes ✓.

**Fuzz** (`./target/release/veyra fuzz --iterations 2000
--seed 42`, log `~/workspace/m55-logs/fuzz.log`):
**2000/2000, 0 panics** (slowest iteration 1155 µs, #1710).

## §5 — Limitations (honest, not regressions)

### §5.1 — Tier 2 did not land

- `input[type=image]` still lays out 0×0: the resource
  collector never fetches its `src`, so there is no
  intrinsic size to use. Needs the collector change
  (plan §6 follow-up).
- Select has no dropdown-arrow width allowance: Veyra
  paints no arrow, and no number is justifiable from the
  measurer (plan §6 follow-up).

### §5.2 — Non-text-like input types get the text-like default

`file`, `range`, `color`, date/time inputs (and unknown
types) size as `size`×ch × 1 line. Chrome sizes some of
these wider (date inputs especially). Deliberate: a
sane visible box beats a zero box, and per-type widths are
a follow-up, not a silent deviation.

### §5.3 — No UA chrome for controls

No UA padding/border/margin/font styling: controls are
visible and correctly sized, but bare (out of scope, per
plan). A `size`/`cols`/`rows` count above ~500k would make
an absurdly wide box (no clamp — Chrome also honours
large counts; no invented cap).

### §5.4 — What M55 does not touch

`check()` / `selectOption()` (El-decided future work),
validation UI, `datalist`, `fieldset`/`legend`, `type=file`
rendering, date/time picker UI, `optgroup` labels in the
select width computation (the width is the sum of the
option texts; `optgroup` labels are not counted).

## §6 — Files & logs

- Plan: `docs/M55_PLAN.md`
- Eval: `docs/FORM_CONTROL_SIZE_EVALUATION.md` (§§1–6;
  §7 is the parent's)
- Code: `crates/veyra-style/src/computed.rs`,
  `crates/veyra-layout/src/lengths.rs`,
  `crates/veyra-layout/src/layout.rs`
- Gates: `crates/veyra-devtools/tests/client/playwright-form-size.mjs`,
  `crates/veyra-devtools/tests/client/cdp-form-size.mjs`
- Logs (`~/workspace/m55-logs/`): `step0-probe.log`
  (+ `m55-probe-step0.mjs`), `build-debug.log`,
  `build-release.log`, `gate1-form-size.log`,
  `gate2-form-size.log`, `run-regressions.sh`,
  `regressions-summary.log`, `regressions/` (per-script
  logs, incl. `playwright-early-dcl-rerun.log`),
  `battery-default.log`, `battery-realtext.log`,
  `battery-nodefault.log`, `battery-stub.log`,
  `battery-true-nodefault.log`, `m11-style.log`,
  `m11-geometry.log`, `fuzz.log`

## §7 — Parent verification & DONE decision (parent)

**Verdict: DONE — verified independently by the parent
2026-11-10 ~12:50 WIB. Every number below was
re-measured by the parent from parent-rebuilt binaries
(debug + release); no builder figure was taken on trust.
Logs: `~/workspace/m55-logs-v/`. This closes the gap
chain M50 → M55.**

### §7.1 — Gates (parent runs, all green)

- **Gate 0:** `cargo test -p veyra-layout --lib m55`
  **5/5** (`gate0-m55.log`).
- **Gate 1:** `playwright-form-size.mjs`
  `{"ok":true,"steps":3}` (`gate1-form-size.log`) —
  including `fill('Elfan')` on the UNSTYLED input.
- **Gate 2:** `cdp-form-size.mjs`
  `{"ok":true,"steps":2}` (`gate2-form-size.log`).

### §7.2 — Regressions (parent runs, unmodified scripts)

- **Gate 1 Playwright: 17/17** — the 16 frozen scripts
  + new `playwright-form-size.mjs` (`regressions/`).
  Early-DCL holds (dclMs 3033 < loadMs 3143).
- **Gate 2 CDP: 27/27** — the 26 frozen scripts + new
  `cdp-form-size.mjs` (`regressions/`).
- **BiDi: 4/4** (`regressions/`).
- **The builder's early-DCL loop failure was a flake:**
  it passed on the parent's FIRST run of the same
  script (3033/3143, same session as the rest of the
  suite) — a title-read racing the parse right after
  the DCL goto, on a fixture with zero form controls.
  No gate was edited; the diagnosis is accepted.

### §7.3 — Battery (parent runs, sequential, idle VM)

| Suite | M54 baseline | M55 parent | Builder | Match |
|---|---|---|---|---|
| default | 1007 | **1012/0** | 1012/0 | ✓ |
| real-text | 1027 | **1032/0** | 1032/0 | ✓ |
| no-default (M51 sense) | 1007 | **1012/0** | 1012/0 | ✓ |
| stub | 45 | **45/0** | 45/0 | ✓ |
| paint | 36 | 36 (in default log) | 36 | ✓ |
| bidi | 42 | 42 (in default log) | 42 | ✓ |
| devtools | 106 | 106 (in default log) | 106 | ✓ |

Exactly the predicted +5 (all in `veyra-layout` lib,
now 115 tests), zero failures in every run. No
known-flake re-run was needed.

- **M11 hashes unmoved** (`m11-style.log`,
  `m11-geometry.log`): style `0x6a9085a8656cf962` ✓,
  all six geometry hashes ✓.
- **Fuzz 2000/2000, 0 panics** (`fuzz.log`, parent run
  on the parent-rebuilt release binary; slowest
  18237 µs #0 — slowest-iteration varies run to run,
  not a signal).
- **True no-default 70/47 — unchanged**
  (`battery-true-nodefault.log`, exit 101 as expected).
  The parent grepped the log: the only two "form"
  matches are PASSING tests (`form_fixture_keeps_values_
  and_raw_script ... ok`, and "malformed" matching the
  substring) — zero failing test mentions layout, m55,
  or form. No new failure class.

### §7.4 — Deviations: both verified from source, accepted

1. **Select width is the SUM of the option widths, not
   the longest** — the plan's §3 gloss was wrong, the
   builder's correction is right, and the parent
   confirmed the mechanism in `lengths.rs:447`:
   *"Inline content: min = longest word/atomic, max =
   sum."* The options lay out inline on one line, so
   max-content is the sum (24 + 144 = 168, exactly the
   parent's Step 0 probe). The width rule itself is
   untouched by M55; Gate 0 pins 168 with the comment.
   This is a plan-gloss correction, not a behaviour
   change. (Chrome sizes a select to the longest option
   — Veyra's sum behaviour is a real divergence from
   Chrome, documented here: for the 2-option fixture it
   is 168 vs Chrome's ~144+arrow. A future milestone
   can make select width = longest option + arrow when
   the control gets real dropdown rendering; until then
   the gate pins what Veyra does.)
2. **Width branch placed BEFORE the empty-children arm**
   — forced by the fact, confirmed by the parent in
   `build.rs:271` (`collect_raw_children` turns EVERY
   text child, including a textarea's raw text, into a
   layout child), that `<textarea>hello</textarea>` HAS
   a text layout child. The plan's placement would have
   measured the text instead of `cols`. Same rule, wider
   placement; the select exclusion is preserved.
3. **Tier 2 did not land** (`input[type=image]`,
   select arrow allowance) — accepted, stays a named
   follow-up. The `type=image` case still lays out 0×0
   (§5.1) — the only control left with a zero box, and
   it needs the resource collector, not a layout tweak.

### §7.5 — What the parent additionally checked

- `grep -rn "m55-" crates/` = 0. No frozen script
  changed (only the two NEW gate scripts). No stray
  veyra processes after the runs.
- The `ch = 8px` constant: consistent with the
  fallback measurer (0.5em/char at 16px) AND with the
  parent's own Step 0 probe (`"Btn"` = 24px = 3ch,
  options sum = 168px = 21ch — both exact multiples
  of 8). Gate 0's `FixedMeasurer(0.5)` is the same
  measurer by construction, not a coincidence.
- The hidden-input rule (`display: none`) is asserted
  by Gate 0 (`find_by_node` returns `None`) and by
  Gate 1 (`isVisible()` false) — a hidden input no
  longer lays out 800×0.
- **Step 0 was done properly:** the builder re-ran the
  parent's probe BEFORE any code change and reproduced
  every number exactly, and checked the M11 fixtures
  from source (no form controls in any of them) before
  touching the UA sheet. The hash tests then confirmed
  it empirically.

### §7.6 — Chain status

**The gap chain M50 → M51 → M52 → M53 → M54 → M55 is
COMPLETE.** Every milestone was verified independently
by the parent with measured numbers. The per-milestone
pick cadence resumes: nothing further in this chain is
authorized, and the next milestone waits on El's call.

### §7.7 — Named follow-ups (from this milestone)

- `input[type=image]` intrinsic size (needs the
  resource collector to fetch its `src` — the only
  control still laying out 0×0).
- Select width = longest option + arrow (Chrome
  behaviour) when dropdown rendering exists; select
  arrow allowance; `optgroup` labels in the width
  computation.
- Per-type input widths (date/time inputs wider, per
  Chrome); `type=file` rendering; `datalist`;
  `fieldset`/`legend` layout; UA padding/border/font
  styling for controls.
- The 47 ungated js-dependent tests in the true
  no-default configuration (unchanged since M52).
- Fixing the corrupt 1×1 PNG fixture in
  `cdp-preload.mjs` (M54 finding); exact per-text-node
  fragment rects for Range (M54); `Document` global,
  `DOMRect`, `createTreeWalker` + `NodeFilter`,
  `window.getSelection`, `isContentEditable`, Range
  mutation methods, reactive img fetch on `src` set,
  `HTMLInputElement.checked` / `check()` /
  `selectOption()` (El-decided future work).
