# M55 — Intrinsic form-control size

**Status: DONE — verified by parent 2026-11-10 ~12:50 WIB
(see `docs/FORM_CONTROL_SIZE_EVALUATION.md` §7). Build complete.
This is the LAST milestone in El's gap chain
(M50 → M51 → M52 → M53 → M54 → M55).**

## §0. Audit (parent, verified from source + live probe)

### The M38 finding, reproduced by the parent

M38 found unstyled `<input>` = 800×0 and `<textarea>` =
0×0, so the Playwright driver calls them "not visible"
and `fill()` fails. The parent re-probed it live
(2026-11-10, debug binary, viewport 800, `/tmp/m55-probe.mjs`
— a throwaway probe, NOT a gate) via raw CDP
`getBoundingClientRect()` + `getComputedStyle().display`:

| Control | display | rect (x·y·w·h) | Notes |
|---|---|---|---|
| `<input type=text>` | inline | 0·12.8·**800·0** | M38 confirmed |
| `<input type=checkbox>` | inline | 0·32·**800·0** | same |
| `<input type=submit value=Go>` | inline | 0·51.2·**800·0** | same |
| `<input type=text size=10>` | inline | 0·89.6·**800·0** | `size` ignored |
| `<textarea>` (empty) | inline | 0·0·**0·0** | M38 confirmed |
| `<textarea cols=10 rows=3>` | inline | 0·0·**0·0** | `cols`/`rows` ignored |
| `<select>` (2 options) | inline | 0·57.6·**168·19.2** | WORKS — sizes to longest option |
| `<button>Btn</button>` | inline-block | 168·57.6·**24·19.2** | WORKS — sizes to content |
| `<button></button>` (empty) | inline-block | 192·70.4·**0·0** | zero box |

Line-height is 19.2px at the 16px default font (1.2×,
`layout.rs:1595` comment; `resolve_line_height`,
`lengths.rs:185` — `normal` → `measurer.line_height`).
`getComputedStyle().fontSize` returns `undefined`
(unmodeled prop, M37 behaviour) — the layout font-size
is 16px internally.

### Why (mechanism, read from source)

- **UA stylesheet has NO form-control rules at all**
  (`user_agent_stylesheet`, `computed.rs:89`): only
  `img` and `button` get `display: inline-block`. So
  `input`/`textarea`/`select` fall to the CSS initial
  `display: inline` — and an inline leaf with no laid-out
  text gets a zero box (textarea) or, for `input`, a box
  that stretches to the line width (800) with zero height.
- **Width path** (`preferred_widths`, `lengths.rs:230`):
  definite CSS width wins first; then the
  `children.is_empty()` arm has an `img`-only branch
  (width attribute → decoded intrinsic width, else
  `(pad_border, pad_border)` = 0). Form controls fall
  through to that same 0. `select` escapes only because
  it HAS children (option text) — the normal text path
  measures them.
- **Height path** (`layout_node`, `layout.rs:439`): auto
  height falls to `intrinsic_replaced_height(node,
  content_width, content_height)` (`layout.rs:922`) —
  img-gated inside (height attribute wins, else intrinsic
  height scaled to the used width, else the content
  height = 0 for an empty box). It early-returns
  `content_height` when the node HAS children — which
  matters for `select` below.
- **Attributes are readable in layout:** `attr_size(dom,
  attr)` (`lengths.rs:27`, parses a non-negative float,
  `None` otherwise) is already used for `img` width/
  height attributes; `node.node` (NodeRef) +
  `get_attribute` give `type`/`size`/`cols`/`rows`/
  `multiple` the same way.
- **Text measurement is available:** `TextMeasurer::
  measure_text(text, font_size, font_family, weight)`
  (`text.rs:13`); `resolve_line_height` is in scope in
  both the width and height paths (`font_size` is a
  local in `layout_node`, `ctx.measurer` is used by the
  existing `preferred_widths` call).

### Veyra's own defaults (parent decision — NOT Chrome's pixels)

Chrome's defaults assume a 13.33px form-control font;
Veyra's default font is 16px. The gates pin VEYRA's
numbers, derived from Veyra's own measurer at the
element's font size — never Chrome's exact pixels:

- **ch unit** = `measure_text("0", font_size, …)` (the
  standard `ch` definition). At 16px expect ~8–9px.
- **line-height** = `resolve_line_height` (19.2px at
  16px). This is the control height unit.
- **input (text-like types):** content width = `size`
  (default 20, invalid/≤0 → 20) × ch; content height =
  one line-height.
- **textarea:** content width = `cols` (default 20) ×
  ch; content height = `rows` (default 2) × line-height.
- **select:** keep the current behaviour (width = longest
  option text — PROVEN working by the probe); height =
  visible rows × line-height, where visible rows =
  `size` attr if present, else 4 when `multiple`, else
  1. (The select height needs the special case in §2 —
  it HAS children, so the img-style early return must
  not swallow it.)
- **checkbox / radio:** 13×13 border-box (Chrome's UA
  fixed size; font-independent).
- **button / submit / reset inputs:** shrink-to-fit on
  the label text (current button behaviour — PROVEN
  working); label = `value` attribute, else `"Submit"`
  for submit, `"Reset"` for reset (Chrome defaults);
  **empty button** (no text, no value) → width = 2ch,
  height = one line-height (Veyra's own minimum — a
  zero box is not a button the driver can see).
- **CSS wins:** a definite CSS `width`/`height` still
  beats the intrinsic size (the existing order in
  `preferred_widths` and in `layout_node` — do not
  change it). Attributes are presentational hints
  below author CSS, same as the img rule.

## §1. Scope

### Tier 1 (must — the milestone is not done without these)

1. **UA stylesheet** (`computed.rs:89`): add
   `input, textarea, select { display: inline-block; }`
   and `input[type=hidden] { display: none; }` (Chrome
   hides hidden inputs — today they lay out 800×0).
   No other UA rule changes: NO UA padding/border/margin
   for controls (cosmetic scope creep — the driver's
   visibility check needs non-zero boxes, not chrome).
2. **`preferred_widths` branch** (`lengths.rs`, in the
   `children.is_empty()` arm next to the img branch):
   for `input`/`textarea`/`button` (empty), return the
   intrinsic content width + `pad_border` as
   `(min, max)` — same shape as the img branch (CSS
   width already returned above; the `size`/`cols`
   attributes are read with `attr_size`-style parsing,
   clamped to ≥1, invalid → default). `select` does NOT
   go through this arm (it has children — its width
   already works; do not touch it).
3. **Intrinsic-height branch** (`layout.rs`, generalise
   `intrinsic_replaced_height` or add a sibling called
   from the same `layout.rs:439` site): for auto height
   with no definite CSS height — input (text-like) →
   one line-height; textarea → `rows` × line-height;
   checkbox/radio → 13px; button/submit/reset (empty
   or label) → one line-height; **select → visible
   rows × line-height (BEFORE the children early-return
   — select has children and the current early return
   would swallow it)**. `font_size` + `ctx.measurer`
   are in scope at the call site; pass them in (do not
   invent a second channel — the engine does NOT need
   to change; layout reads attributes + measurer
   directly, exactly like the img path does).
4. **Step 0 probe (builder's first action, recorded in
   the eval):** re-run the parent's probe table above
   against the CURRENT tree and confirm the numbers
   match (800×0 / 0×0 / 168×19.2 / 24×19.2 / 0×0);
   ALSO check whether any M11-hash fixture document
   contains a form control — if the UA-sheet change
   moves a hash, STOP and report which fixture and why
   (parent decides; do not silently update a hash).

### Tier 2 (land if cheap; otherwise named follow-up)

- `input[type=image]`: size like `img` from its `src`
  intrinsic size (needs the resource collector to fetch
  it — `load_images` only collects `<img src>` today;
  if that is more than a small change, it is a
  follow-up, not Tier 2).
- `select` dropdown-arrow width allowance (Chrome adds
  ~arrow width; Veyra paints no arrow — only if the
  builder can justify a number from the measurer, else
  follow-up).

### Explicitly OUT of scope

- UA padding/border/margin/font styling for controls,
  `datalist`, date/time picker UI, `fieldset`/`legend`
  layout, `type=file` rendering, validation UI,
  `check()`/`selectOption()` (El-decided future work),
  any engine/resource change, any style/layout change
  beyond the two branches + the UA rules (M11 hashes
  must not move).

## §2. Design notes for the builder

- The two branches are the SAME rule in two places
  (width in `lengths.rs`, height in `layout.rs`) —
  mirror the img precedent in both, do not invent a
  new mechanism. A small shared helper
  (`form_control_intrinsic(node, font_size, measurer) ->
  Option<(f32, f32)>` returning content width/height,
  or two one-purpose helpers) keeps the numbers in ONE
  place — the width and height branches MUST agree on
  the same defaults (20/2/13/1ch rules from §0), or a
  control gets a width from one rule and a height from
  another.
- Attribute parsing: reuse `attr_size` where the value
  is a px-ish number; `size`/`cols`/`rows` are COUNTS
  (integers ≥1) — parse as `u32`, invalid/≤0/missing →
  the §0 default. `type` defaults to `text` when the
  attribute is absent (per HTML spec); unknown `type`
  values behave as `text` (per spec — do not throw).
- Checkbox/radio: the 13×13 is a BORDER-box size
  (content + pad/border is 0 today, so content = 13).
- The `select` height case: the ONLY control whose
  height branch must run DESPITE having children. Put
  the select check first inside the height function,
  before the `!children.is_empty()` early return.
- `button` with text keeps the current path (its
  children lay out inline — do not route it through
  the intrinsic branch when it has children; only the
  EMPTY button needs the 2ch × line-height floor).
- `input[type=hidden]` → `display: none` in the UA
  sheet is the whole fix for hidden inputs; verify the
  gate asserts they get a zero box AND are excluded
  from the visible-controls assertions (a hidden input
  must not count as a failure of "every control is
  visible").

## §3. Gates (all must be green; builder writes them)

- **Gate 0 — Rust tests.** New tests in veyra-layout
  (and veyra-style for the UA rules if the builder
  prefers): pin the EXACT Veyra numbers with the test
  measurer at 16px (record the measured `ch` value in
  the eval — do not hardcode a `ch` you did not
  measure): unstyled text input = 20ch × 1 line;
  `size=10` input = 10ch × 1 line; `size=0`/`size=abc`
  → 20ch; textarea = 20ch × 2 lines; `cols=10 rows=3`
  → 10ch × 3 lines; checkbox/radio = 13×13;
  submit with `value="Go"` = text width × 1 line;
  submit without value = `"Submit"` width × 1 line;
  empty button = 2ch × 1 line; button with text =
  text width × 1 line (unchanged); select (2 options)
  = longest-option width × 1 line; `select[size=3]`
  = same width × 3 lines; `select[multiple]` = same
  width × 4 lines; `input[type=hidden]` = zero box;
  CSS `width:100px` on an input wins over intrinsic;
  CSS `height:50px` on a textarea wins over intrinsic.
- **Gate 1 — Playwright.** NEW
  `playwright-form-size.mjs`: unstyled controls in a
  plain fixture — every visible control's
  `boundingBox()` is non-zero with sane proportions
  (input wider than tall, textarea taller than input,
  checkbox square-ish); `page.locator('#inp').fill('Elfan')`
  GREEN on the UNSTYLED input (this is the M38
  failure, end to end — no explicit size in the
  fixture); `isVisible()` true for input/textarea/
  select/button, false for the hidden input.
- **Gate 2 — raw CDP.** NEW `cdp-form-size.mjs`:
  same surface via `Runtime.evaluate` (boxes +
  `getComputedStyle().display` + fill via
  `Input.dispatchKeyEvent` or a value-set + `input`
  event — the builder picks the honest minimal check;
  do NOT fake a fill by setting `.value` directly and
  calling it a fill).
- **Regressions (must stay green, unmodified):** Gate 1
  16 scripts, Gate 2 26 scripts, BiDi 4 scripts
  (post-M54 suite). The two NEW gate scripts join the
  suite afterwards (17 + 27). Pay special attention to
  `playwright-keyboard.mjs` / `cdp-input-keyboard.mjs`
  (their fixtures use EXPLICIT sizes — they must stay
  green, proving CSS still wins) and `cdp-node-global` /
  `playwright-dom-mo` (button fixtures).

## §4. Battery + guardrails (parent-verified baselines)

- Post-M54 baselines: **default 1007, real-text 1027,
  no-default (M51 sense) 1007, stub 45, paint 36, bidi
  42, devtools 106.** The builder's run must match or
  exceed these (new tests ADD to the counts; a DROP is
  a regression until proven otherwise).
- **M11 hashes must not move** (style
  `0x6a9085a8656cf962`, flex-grid `0xcb0928bc735737b3`;
  geometry layout-1000 `0x4ce347036db9a169`,
  layout-10000 `0x4b8561e050956a0d`, layout-block
  `0x8c6fc9f7a14434c7`, layout-flex100
  `0xbe223f555cf2551a`, layout-grid10x10
  `0xd91d7e71817466e3`, layout-flex-in-grid
  `0x096f805fbe8b3dbc`). If the UA-sheet change moves
  one, the builder STOPS and reports (see §1.4) — a
  hash is never updated to match a behaviour change.
- **Fuzz 2000/2000, 0 panics** (`./target/release/veyra
  fuzz --iterations 2000 --seed 42`).
- True no-default (`-p veyra-engine-api` alone,
  `--no-fail-fast`): post-M54 baseline **70 passed /
  47 failed** — all failures pre-existing js-dependent
  tests with no `cfg` gate. No new failure class.
- Run suites SEQUENTIALLY on the idle VM (M53 orphan
  lesson: never start a second full run beside one).
- `grep -rn "m55-" crates/` must be 0; no frozen
  script changed.

## §5. Files the builder will most likely touch

- `crates/veyra-style/src/computed.rs` — UA sheet rules
  (`user_agent_stylesheet`).
- `crates/veyra-layout/src/lengths.rs` — `preferred_widths`
  form-control branch (+ shared intrinsic helper).
- `crates/veyra-layout/src/layout.rs` — height branch at
  `layout.rs:439` / `intrinsic_replaced_height`.
- `crates/veyra-layout/tests/` — new Gate 0 tests
  (form-control sizes).
- `crates/veyra-devtools/tests/client/playwright-form-size.mjs`
  (NEW), `cdp-form-size.mjs` (NEW).
- `docs/FORM_CONTROL_SIZE_EVALUATION.md` (NEW) — the eval
  doc, §§1–6 by the builder; parent writes §7.

## §6. Named follow-ups (NOT this milestone)

- `input[type=image]` intrinsic size (needs the
  resource collector to fetch its `src`).
- Select dropdown-arrow width allowance; `optgroup`
  labels in the longest-option computation.
- UA padding/border/font styling for controls
  (Chrome-like chrome); `datalist`; date/time inputs'
  wider defaults; `type=file` rendering.
- Exact per-text-node fragment rects for Range
  (M54 follow-up), `Document` global, `DOMRect`,
  `createTreeWalker` + `NodeFilter`, `window.getSelection`,
  `isContentEditable`, Range mutation methods, reactive
  img fetch on `src` set, `HTMLInputElement.checked` /
  `check()` / `selectOption()` (El-decided future work),
  fixing the corrupt 1×1 PNG fixture in
  `cdp-preload.mjs` (M54 finding).
