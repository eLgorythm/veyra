# M56 — `input[type=image]` intrinsic size + fetch + paint Evaluation (§§1–6)

## §1 — The gap, and the driver contract

M55 closed the intrinsic-size gap for every form control *except*
`input[type=image]`, which it left explicitly at 0×0: the type
needed the resource collector, not a size table. Until M56 an
`<input type=image src="...">` was a dead control in Veyra:

- Step 0 probe (before any edit, `~/workspace/m56-logs/step0-probe.log`,
  script `~/workspace/m56-logs/m56-probe-step0.mjs`, 100×100 red PNG
  fixture `~/workspace/m56-logs/img100.png`): the sibling `<img>`
  measured `0x-87.2x100x100` (the negative y is the inline-baseline
  placement — the image sits on the baseline, see §5), while both
  `<input type=image>` elements measured `100x12.8x0x0` — **0×0**.
  The local server saw hits `["/", "/img100.png?img",
  "/img100.png?img"]`: the input's src (`?input`) was **never
  requested**. The plan's gap, confirmed exactly.
- The driver contract is the same as for `<img>`: Playwright's
  `click()` needs a non-zero visible box, and `isVisible()` needs a
  non-zero box. A 0×0 input is unclickable and invisible to the
  driver, so any Playwright script that clicks an image input
  fails before M56.

The bar for this milestone is parity with `<img>`: same fixture,
same src, same box, same paint. Broken src behaves like a broken
img (no decoded size → 0×0 box, M4 placeholder in paint — no
invented broken-image size). Form submission does **not** exist in
Veyra, so the gates assert box + paint, NOT submission.

Out of scope (not built, not gated): `.complete` / `.naturalWidth` /
`.src` bindings on the input (Chrome has none on inputs); form
submission / click-coordinate submission (`ismap`, `usemap`);
`alt`-text rendering; broken-image icon rendering; any change to
the img path's behaviour; M11 hashes must not move.

## §2 — Design (what was built, and the load-bearing choices)

### One shared predicate, seven sites

The plan's §0 table listed six img-gated sites. Implementation
found a **seventh**: the intrinsic-size map is only copied onto
`LayoutNode`s for `<img>` tags at tree-build time
(`veyra-layout/src/build.rs:178`). The input's map entry existed
after the `apply_image_sizes` change, but was never attached to its
layout node, so every layout branch read `None` — the first Gate 0
layout run failed 3/4 with `0 != 100` on the input width. The fix
is the same shared predicate at that site. The plan's table was
incomplete, not wrong: same predicate, same channel, no scope
change. The seven sites:

| Site | File:line | Change |
|---|---|---|
| Shared predicate (new) | `veyra-dom/src/node.rs:260` | `Node::is_image_element()`: `img`, or `input` with `type` attr `eq_ignore_ascii_case("image")` |
| Resource collection | `veyra-resource/src/loader.rs:839` (`collect_resources`) | `"input"` arm: type=image + non-empty `src` → `ResourceKind::Image` |
| Preload scan (Tier 2) | `veyra-resource/src/scan.rs:181` | input branch in `maybe_emit` (type decoded with the tokenizer's entity decoder first, mirroring the script arm) |
| Size feed | `veyra-engine-api/src/lib.rs:3639` (`apply_image_sizes`) | `!node.borrow().is_image_element()` |
| Intrinsic attach (7th site) | `veyra-layout/src/build.rs:178` | gate extended from `tag_name() == Some("img")` to `is_image_element()` |
| Layout width | `veyra-layout/src/lengths.rs:272` (`preferred_widths`, empty-children arm) | img branch uses `is_image_element()` |
| Layout height | `veyra-layout/src/layout.rs:941` (`intrinsic_replaced_height`) | uses `is_image_element()` |
| Paint | `veyra-paint/src/display.rs:~1066` | Image-item predicate uses `is_image_element()`; `src` lookup + `DisplayItem::Image` scaled to the layout box unchanged |

The predicate lives on the DOM node type because all four crates
already depend on `veyra-dom`; no new shared crate was created
(plan §2, first option). `form_control_intrinsic` keeps returning
`None` for type=image (the M55 decision stands) — verified from
source before editing: the form-control check in `preferred_widths`
runs first (line 368), the empty-children img arm after it, so the
input falls through to the img branch. `width`/`height` attributes
are honoured automatically by the existing img branches; CSS width
/height still win. `collect_resources` dedups by (URL, kind), so an
img + an input sharing one URL fetch once (asserted end to end in
Gate 0). The M54 image-state map is keyed by URL, so a type=image
src lands in it — but the bindings live on
`HTMLImageElement.prototype` only, so there is no `.complete` on
inputs (out of scope, deliberately).

### What was verified from source before editing

- `form_control_intrinsic` returns `None` for `"image"`
  (`lengths.rs` ~95); `preferred_widths` form-control check first,
  img arm after.
- `load_images` (`lib.rs:3520`) filters `requests` by
  `ResourceKind::Image`, so the `collect_resources` arm is
  sufficient — no separate img scan there.
- `inline.rs:715` already treats `input` as atomic-inline; no
  change needed there.
- A grep for remaining functional img gates after the edits shows
  only: `node.rs:31` (void elements), `tree_builder.rs` void lists,
  `bindings.rs:1814` (`HTMLImageElement` tag map — correctly
  img-only), `inner_text.rs:262` (alt handling — correctly
  img-only). None needs M56 changes.

## §3 — Implementation

Files changed (all in `~/workspace/veyra`):

- `crates/veyra-dom/src/node.rs` — `Node::is_image_element()`
  (after `tag_eq_ignore_case`, node.rs:260).
- `crates/veyra-resource/src/loader.rs` — `"input"` arm in
  `collect_resources`; `javascript:` scheme check below the match
  covers it.
- `crates/veyra-resource/src/scan.rs` — Tier 2 input branch in
  `maybe_emit` + doc comment updated to list
  `<input type=image src>`.
- `crates/veyra-engine-api/src/lib.rs` — `apply_image_sizes`
  uses the predicate.
- `crates/veyra-layout/src/build.rs` — intrinsic attach gate
  extended (the seventh site; see §2).
- `crates/veyra-layout/src/lengths.rs` — `preferred_widths` img
  branch uses the predicate; stale M55 comments updated
  (`form_control_intrinsic` doc + `"image" => None` comment now
  say M56; empty-children arm comment mentions input[type=image]).
- `crates/veyra-layout/src/layout.rs` — `intrinsic_replaced_height`
  uses the predicate; doc comment updated to
  `<img>` / `<input type=image>`.
- `crates/veyra-paint/src/display.rs` — Image-item predicate uses
  the predicate; comment updated.

New tests / gates:

- Gate 0 Rust tests (11 total): `collect_image_inputs_as_images`
  (loader.rs), `scan_collects_image_inputs` (scan.rs), 4 layout
  tests in `layout.rs` via a generic helper
  `layout_node_with_intrinsic(html, entries)` (`m56_image_input_uses_intrinsic_size_like_img`,
  `m56_image_input_width_attr_and_css_width`,
  `m56_image_input_without_intrinsic_is_zero_like_img`,
  `m56_image_input_type_match_is_case_insensitive`), 2 paint tests
  in `display.rs` (`image_input_with_decoded_image_emits_image_item`,
  `image_input_without_decoded_image_keeps_placeholder`), and a new
  engine integration file
  `crates/veyra-engine-api/tests/image_input.rs` (3 tests) with a
  new server route `/page-image-input.html` in `tests/server.rs`
  (img + input[type=image] with good `/img.png` and broken
  `/missing.png`, side by side).
- Gate 1 (new):
  `crates/veyra-devtools/tests/client/playwright-image-input.mjs`
  (3 steps).
- Gate 2 (new):
  `crates/veyra-devtools/tests/client/cdp-image-input.mjs`
  (2 steps, incl. the screenshot pixel check).

No frozen script was changed. `grep -rn "m56-" crates/` = 0
(test functions use the `m56_` underscore convention, as M55's
did).

## §4 — Gates

### Gate 0 — Rust tests (11/11)

| Test | Result |
|---|---|
| `collect_image_inputs_as_images` (loader) | PASS — type=image collected as Image; `TYPE=IMAGE` upper collected; type=text / missing type / empty src NOT collected; img + two inputs sharing `/a.png` dedup to ONE request; `javascript:` → 1 error `UnsupportedScheme` |
| `scan_collects_image_inputs` (scan) | PASS — same set as the collector |
| `m56_image_input_uses_intrinsic_size_like_img` (layout) | PASS — img + input both 100×100 |
| `m56_image_input_width_attr_and_css_width` (layout) | PASS — width="50" → 50×50 aspect-kept; CSS width:80px → 80×80 |
| `m56_image_input_without_intrinsic_is_zero_like_img` (layout) | PASS — both 0×0, no intrinsic map |
| `m56_image_input_type_match_is_case_insensitive` (layout) | PASS — `TYPE=IMAGE` → 100×100; type=text with an intrinsic entry keeps text-like 160×19.2 |
| `image_input_with_decoded_image_emits_image_item` (paint) | PASS — input with CSS 20×10, Image item at rect (0,0,20,10), 2×2 red image, not tiled |
| `image_input_without_decoded_image_keeps_placeholder` (paint) | PASS |
| `apply_image_sizes_feeds_image_inputs_like_imgs` (engine) | PASS — input pointer IS in the intrinsic-sizes map as Some((100,100)) for good src, ABSENT for broken; same for img |
| `image_input_box_matches_img_box` (engine) | PASS — 100×100 vs 0×0 parity |
| `image_input_shared_url_fetched_once` (engine) | PASS — one Image load for shared `/img.png` |

Note: the first Gate 0 layout run was 1 passed / 3 failed
(input width 0, not 100) — that failure is what exposed the
seventh site (`build.rs:178`). After the fix: 4/4. The engine
test file had one `unused_mut` warning (`let mut engine` in the
shared-URL test); fixed by removing `mut`.

### Gate 1 — Playwright (3/3)

`playwright-image-input.mjs` — fixture pairs every input with a
sibling `<img>` with the same src (100×100 red PNG generated
in-script with built-in `zlib` + a small CRC32 table; no external
files). Steps: (1) boxes — img/inp 100×100, img404/inp404 0×0,
inpnosrc 0×0, inpw/imgw 50×50 (width attr), inpcss/imgcss 80×80
(CSS width), inptext (type=text with src, negative control)
160×19.2; (2) `isVisible()` true for the good input, false for
broken/no-src; (3) `click()` on the good input does not throw and
navigates NOWHERE (URL stays the fixture URL — no form
submission exists). Output: `{"ok":true,"steps":3}`.

First run failed with `#inp: expected 100x100, got 0x0` — the
debug binary was stale (edits made, no rebuild yet). After
`cargo build --offline` (debug) + `--release`: 3/3. That failure
was a stale-binary artifact, not a code bug.

### Gate 2 — CDP + screenshot pixels (2/2)

`cdp-image-input.mjs` — same fixture and box table via
`Runtime.evaluate` (returnByValue), PLUS a screenshot pixel
check: `Page.captureScreenshot` clipped to the input's rect and
to the img's rect, each PNG decoded by a minimal in-script
decoder (RGBA8, all five filters, Node `zlib.inflateSync`) and
a 5×5 grid of sampled pixels asserted red (255,0,0) — the
image's colour, not the white page background. Output:
`boxes OK`, `paint #inp OK (25/25 red)`, `paint #img OK (25/25
red)`, `{"ok":true,"steps":2}`.

Two fixture/gate fixes during the run, both documented in the
script comments (neither is an engine change):

1. First run: screenshot came back 100×33. The input's rect top
   was at y ≈ −67 — inline replaced elements sit ON the
   baseline, so a 100px image's top is `12.8 − 100` below the
   spacer. The clip is intersected with the viewport, hence
   ~33px. Fixed by a 120px spacer div (puts the whole row at
   positive y); the same quirk showed in the Step 0 probe
   (img at y=−87.2).
2. Second run: screenshot came back 100×101. The server snaps
   the float clip to an integer rect (floor origin, ceil far
   edge — `server.rs:452`, M26 rule), and the box y is
   fractional (x.8, the 12.8px baseline offset), so the snapped
   height is 101. The gate now asserts the snapped size
   exactly (`floor` origin / `ceil` far edge) and samples in
   box-relative coordinates so every sample stays inside the
   box.

### Regressions (unmodified scripts)

- Gate 1: 18/18 (17 pre-M56 + new `playwright-image-input.mjs`).
- Gate 2: 28/28 (27 pre-M56 + new `cdp-image-input.mjs`).
- BiDi: 4/4 (`puppeteer-contexts-bidi`,
  `puppeteer-test-bidi`, `puppeteer-test-mo`,
  `puppeteer-test-window-events`).
- Total: **50/50**. `cdp-preload.mjs` (Tier 2 landed) and
  `playwright-form-size.mjs` / `cdp-form-size.mjs` (M55) all
  pass. Logs: `~/workspace/m56-logs/reg-*.log`.

### Battery (all green; driver `~/workspace/m56-logs/run-battery.sh`)

| Config | M55 baseline | M56 | Δ |
|---|---|---|---|
| default | 1012 | **1023 / 0 failed** | +11 |
| real-text | 1032 | **1043 / 0 failed** | +11 |
| no-default (workspace) | 1012 | **1023 / 0 failed** (see note) | +11 |
| stub (`-p veyra-js --no-default-features`) | 45 | **45 / 0 failed** | 0 |
| true no-default (`-p veyra-engine-api --no-default-features --no-fail-fast`) | 70 / 47 | **70 / 47** | 0 |
| paint | 36 | **38** | +2 |
| bidi | 42 | **42** | 0 |
| devtools | 106 | **106** | 0 |

The +11 lands exactly in the expected bins (per-binary diff
M55→M56 default log): `image_input` +3, `veyra_layout` +4,
`veyra_paint` +2, `veyra_resource` +2; every other binary
unchanged. Paint = lib 11 + display_list 17 + raster 10 = 38
(the `paint` binary with 5 tests is `veyra-engine-api`'s
`tests/paint.rs`, not counted in the paint total — same as
M55). Bidi = lib 21 + integration 21; devtools = lib 5 +
integration 101 (the two crates share the binary name
`integration`, 122 combined — unchanged from M55).

Note on the no-default run: the battery script's bare
`cargo test --offline --no-default-features` exited 101 with
866 passed / 1 failed — the single failure is the **known
flake** `layout::tests::m12_probe_layouts_stay_out_of_phases`
(probe-counter race; see the standing known-flakes list),
and cargo's default fail-fast stopped the run there, so 866
is an undercount. Re-run in isolation: **1/1 green**
(`flake-rerun.log`). Re-run of the whole no-default battery
with `--no-fail-fast`: **1023 passed / 0 failed**
(`battery-nodefault-nff.log`), matching the default battery
as feature unification predicts. True no-default failure set
is byte-identical to M55's (47 pre-existing js-dependent
tests, diffed by name).

### M11 hashes

- `m11_style_hashes_unchanged` (`veyra-style`): **PASS** 1/1.
- `m11_geometry_hashes_unchanged` (`veyra-layout`): **PASS** 1/1.

Correction to the battery driver: its m11 step
(`cargo test -p veyra-engine-api --lib m11`) targets the wrong
crate and runs **0 tests** (7 filtered out) — it silently
passed with nothing tested. The hash tests live in
`veyra-style` (`computed.rs:907`) and `veyra-layout`
(`layout.rs:2170`); they were run there
(`battery-m11-style.log`, `battery-m11-geometry.log`). The
driver script should be fixed to those two invocations
(parent's call — the script is shared across milestones).

### Fuzz

`./target/release/veyra fuzz --iterations 2000 --seed 42`:
**2000/2000 iterations, 0 panics** (slowest iteration
11572 µs, #0). Log `~/workspace/m56-logs/fuzz.log`.

## §5 — Limitations (honest, not regressions)

- **Form submission does not exist.** Clicking an image input
  (or a submit input) navigates nowhere and sends nothing.
  Gate 1 asserts exactly that (URL unchanged). This is the
  named M56 follow-up; building it is a separate milestone.
- **`input[type=image]` has no `.complete` / `.naturalWidth` /
  `.src` bindings** — Chrome has none on inputs either. The
  image-state map is keyed by URL, so the src is tracked
  internally, but nothing is exposed on the input element.
- **`src` set after load never fetches** (same as `<img>` in
  Veyra, M54 limitation) — reactive img fetch is a named
  follow-up from M54, unchanged by M56.
- **Inline replaced elements sit on the baseline.** A 100px
  image input as the first inline element in a body sits
  mostly above the viewport (top ≈ −67 with a 20px spacer);
  the same is true of `<img>` — this is pre-existing Veyra
  inline layout behaviour, not an M56 regression. Gates use a
  120px spacer so the fixture row is fully visible.
- **`ismap` / `usemap` click coordinates, `alt`-text rendering,
  broken-image icon rendering** — not built (out of scope).
- **Tier 2 preload scan landed** (scan.rs input branch) and
  `cdp-preload.mjs` still passes; no separate preload timing
  gate was added for input[type=image] — the scan test asserts
  collection, the engine test asserts the single fetch.

## §6 — Files & logs

- Plan: `docs/M56_PLAN.md` (status: IN PROGRESS — parent
  flips to DONE after verification).
- This eval: `docs/IMAGE_INPUT_EVALUATION.md` (§§1–6; §7 is
  the parent's).
- Code: `crates/veyra-dom/src/node.rs`,
  `crates/veyra-resource/src/{loader,scan}.rs`,
  `crates/veyra-engine-api/src/lib.rs`,
  `crates/veyra-layout/src/{build,lengths,layout}.rs`,
  `crates/veyra-paint/src/display.rs`; tests:
  `crates/veyra-engine-api/tests/image_input.rs` (+ route in
  `tests/server.rs`), layout/paint/loader/scan unit tests
  inline; gates:
  `crates/veyra-devtools/tests/client/{playwright,cdp}-image-input.mjs`.
- Logs (`~/workspace/m56-logs/`): `step0-probe.log`,
  `m56-probe-step0.mjs`, `img100.png`, `check.log`,
  `gate0-layout.log`, `gate0-collect.log`, `gate0-scan.log`,
  `gate0-engine.log`, `build-debug.log`, `build-release.log`,
  `gate1-image-input.log`, `gate2-image-input.log`,
  `reg-*.log` (46 Gate 1+2), `reg-bidi-*.log` (4 BiDi),
  `regressions-summary.log`, `regressions-bidi-summary.log`,
  `run-battery.sh`, `run-battery.out`, `battery-progress.txt`,
  `battery-default.log`, `battery-realtext.log`,
  `battery-nodefault.log` (866/1, fail-fast undercount — see
  §4), `battery-nodefault-nff.log` (1023/0),
  `battery-stub.log`, `battery-true-nodefault.log`,
  `battery-m11.log` (0 tests — wrong crate, see §4),
  `battery-m11-style.log`, `battery-m11-geometry.log`,
  `flake-rerun.log`, `fuzz.log`.

## §7 — Parent verification & DONE decision (parent)

**Verdict: DONE. Verified independently by the parent
2026-11-10 ~14:30 WIB. All numbers below are the
parent's own runs (logs `~/workspace/m56-logs-v/`), not
the builder's.**

### Code read (all seven sites, from source)

- `Node::is_image_element()` (`veyra-dom/src/node.rs:260`):
  `img`, or `input` with `type`
  `eq_ignore_ascii_case("image")`. Correct and minimal.
- `collect_resources` `"input"` arm
  (`loader.rs:839`): type=image + non-empty `src` →
  `ResourceKind::Image`; the `javascript:` scheme check
  below the match covers it. `form_control_intrinsic`
  still returns `None` for `"image"` (`lengths.rs:98`,
  comment updated to M56) — the two paths do not both
  claim the node.
- Preload scan Tier 2 (`scan.rs:181`): input branch in
  `maybe_emit`, `type` decoded with the tokenizer's
  entity decoder first, mirroring the script arm.
- `apply_image_sizes` (`lib.rs:3641`), `preferred_widths`
  (`lengths.rs:391`), `intrinsic_replaced_height`
  (`layout.rs:947`), paint (`display.rs:1067`) all use
  the shared predicate. The seventh site is real:
  `build.rs:178` gates the intrinsic-size attach on the
  predicate (before M56 it was img-only, so the map
  entry never reached the input's layout node — the
  builder's first Gate 0 layout run failing 3/4 with
  `0 != 100` is consistent with this, and the fix is
  the same predicate, no scope change).
- Remaining img-only sites are correctly untouched:
  `node.rs:31` (void elements), `tree_builder.rs` void
  lists, `bindings.rs:1814` (`HTMLImageElement` tag map),
  `inner_text.rs:262` (alt handling). No `.complete` /
  `.naturalWidth` on inputs — correct, Chrome has none.

### Gates (parent's own runs)

- **Gate 0: 11/11** — collect 1/1, scan 1/1, layout
  4/4 (`m56_*`), paint 2/2, engine 3/3
  (`image_input.rs`: map entry `Some((100,100))` for
  good src, absent for broken; box parity; shared URL
  fetched once).
- **Gate 1: 3/3** — `playwright-image-input.mjs`
  (`{"ok":true,"steps":3}`: boxes, isVisible, click).
- **Gate 2: 2/2** — `cdp-image-input.mjs`
  (`{"ok":true,"steps":2}`: boxes + paint 25/25 red at
  both the input's and the img's rect).
- **Regressions: 54/54** — the parent loop ran EVERY
  `playwright-*.mjs` (21), `cdp-*.mjs` (28) and
  `puppeteer-*.mjs` (5) script in the two client dirs
  and every log's last line is an `ok:true`. The named
  suite is 18 Gate 1 + 28 Gate 2 + BiDi 4/4 = 50; the
  four extra scripts also pass and are worth naming so
  the counts stop looking wrong: `playwright-probe.mjs`,
  `playwright-test.mjs`, `playwright-wikipedia.mjs`
  (live fetch to en.wikipedia.org, 8.655 ms, title
  "Internet - Wikipedia"), and BiDi's
  `puppeteer-locate-nodes-bidi.mjs` (7 steps, M53's
  gate). The builder's "50/50" was the named suite,
  not an undercount — but the suite definition should
  have said so.

### Battery (parent driver, `~/workspace/m56-logs-v/run-battery.sh`)

- **default 1023/0, real-text 1043/0, no-default 1023/0,
  stub 45/0, true-no-default 70/47** (exit 101,
  expected), **paint 38** (11+17+10), **bidi 42**
  (21+21), **devtools 106** (5+101), **M11 style ✓ /
  geometry ✓** (run in the correct crates),
  **fuzz 2000/2000, 0 panics**. All match the builder's
  numbers exactly; the +11 lands in the expected bins
  (`image_input` +3, `veyra_layout` +4, `veyra_paint`
  +2, `veyra_resource` +2).
- The parent's first battery run caught the known flake
  the builder also hit: `m12_probe_layouts_stay_out_of_phases`
  failed the default run at 866 passed / 1 failed
  (fail-fast undercount; the M56 tests in that log are
  all green, and the m11 geometry hash passed in the
  same run). The parent killed the run and restarted
  with `--no-fail-fast` on all three workspace configs
  — the counts above are the true counts. **Driver
  rule from now on: workspace battery runs always use
  `--no-fail-fast`, or a single known flake silently
  undercounts the run.**
- **Second driver bug, confirmed:** the builder's
  `run-battery.sh` m11 step
  (`cargo test -p veyra-engine-api --lib m11`) runs **0
  tests** (7 filtered out) and exits 0 — the parent
  reproduced it from the builder's own
  `battery-m11.log`. The hash tests live in
  `veyra-style` (`computed.rs:907`) and `veyra-layout`
  (`layout.rs:2170`); the parent ran them there (both
  1/1 green) and fixed the builder's M56 driver in
  place. The parent's driver already runs the two
  correct invocations and is the reference for M57+.

### Corrections to the builder's record

- Regressions are 50 named-suite scripts, and 54
  scripts total in the two client dirs — all green.
  The eval's §4 "50/50" is the suite count; the four
  extra scripts are listed above.
- The battery driver needed two fixes (fail-fast
  undercount + wrong-crate m11), both applied by the
  parent and recorded here, not silently patched.

### Follow-ups carried forward (unchanged)

Form submission (clicking an image/submit input still
navigates nowhere — no submission path exists in
Veyra); `ismap`/`usemap` coordinates; `alt`-text and
broken-image-icon rendering; reactive `src`-set fetch
(M54); select width = longest option + arrow (M55).
`input[type=image]` has no `.complete` — by design,
Chrome agrees.
