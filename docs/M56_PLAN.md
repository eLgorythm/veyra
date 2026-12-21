# M56 — `input[type=image]` intrinsic size + fetch + paint

**Status: DONE — verified by parent 2026-11-10 ~14:30 WIB.
See `docs/IMAGE_INPUT_EVALUATION.md` §7.**
Authorized by El 2026-11-10 13:35 WIB ("oke selesaikan
semua" — all four options: type=image, JS history +
traverseHistory, Document global + getSelection,
BiDi network events). Order: M56 type=image → M57 JS
history + BiDi traverseHistory → M58 Document global +
getSelection + createTreeWalker + DOMRect → M59 BiDi
network events.**

## §0. Audit (parent, verified from source)

### The gap

M55 §2.4/§5.1: `input[type=image]` still lays out 0×0 —
`form_control_intrinsic` returns `None` for it, and
nothing else feeds it a size. It is the ONLY control
left with a zero box. Three collection sites are all
img-only, and so are the layout and paint branches:

| Site | File:line | Today | M56 change |
|---|---|---|---|
| Resource collection | `veyra-resource/src/loader.rs:839` (`collect_resources`) | match arm `"img"` → `ResourceKind::Image` | add `"input"` arm: `type` attr `eq_ignore_ascii_case("image")` + non-empty `src` → `ResourceKind::Image` |
| Preload scan | `veyra-resource/src/scan.rs:181` | `tag.name.eq_ignore_ascii_case("img")` branch | Tier 2 (see §1) |
| Size feed | `veyra-engine-api/src/lib.rs:3639` (`apply_image_sizes`) | `tag_name() != Some("img")` → skip | also accept `input` with `type=image` (case-insensitive); the `src` → cache lookup → node-pointer map is unchanged |
| Layout width | `veyra-layout/src/lengths.rs:272` (`preferred_widths`, empty-children arm) | `== Some("img")` | extend the predicate (see §2) |
| Layout height | `veyra-layout/src/layout.rs:941` (`intrinsic_replaced_height`) | `!= Some("img")` → early return | extend the predicate (see §2) |
| Paint | `veyra-paint/src/display.rs:~1066` | `tag_name() == Some("img")` gates the Image item | extend the predicate; `src` lookup + `DisplayItem::Image` scaled to the layout box work unchanged |

### Why this design (no new mechanism)

- The `intrinsic_size` map (node pointer → decoded
  (w,h), fed by `apply_image_sizes` into
  `layout_engine.set_intrinsic_sizes`) already exists
  for img. A type=image input IS a replaced element
  with a decoded size — it joins that channel, it does
  not get a second one.
- `form_control_intrinsic` keeps returning `None` for
  type=image (the M55 decision stands): the img path
  handles it, and the two paths must not both claim the
  node. The builder must verify the call order in
  `preferred_widths` (form-control check first, img
  branch after) still lets type=image fall through to
  the img branch.
- `width`/`height` attributes on the input are honored
  automatically by the existing img branches
  (`attr_size(dom, "width")` / `"height"`) once the
  predicate is extended — Chrome honors them on image
  inputs too. CSS width/height still win (existing
  order, unchanged).
- Dedup: `collect_resources` dedups by (URL, kind), so
  an `<img>` and an `<input type=image>` sharing one
  URL fetch once. The M54 image-state map is keyed by
  URL and populated per fetched URL in `load_images`,
  so a type=image src fetched through batch 2 lands in
  it — but the M54 bindings live on
  `HTMLImageElement.prototype` and an input is an
  `HTMLInputElement`: **`.complete` / `.naturalWidth`
  do NOT appear on the input (Chrome agrees — input
  elements have no `complete`)**. The builder must NOT
  add img bindings to inputs. State this in the eval.
- The paint Image item is scaled to the layout box
  (`rect: bb` in display.rs) — once the layout box is
  the decoded size, the paint is correct with no extra
  work beyond the predicate.

### Driver contract

Playwright `click()` needs a non-zero visible box. After
M56 the input has the image's box and paints the image,
so click targets it. **Form submission does NOT exist
in Veyra at all** — clicking the input submits nothing
(no navigation). The gates assert box + paint, NOT
submission; submission is a named follow-up.

### What "correct" means (parity with `<img>`, not new numbers)

The bar is parity: the same fixture, the same src, an
`<img>` and an `<input type=image>` get the SAME box
and the SAME paint. A broken src behaves like a broken
img (no decoded size → 0×0 box, M4 placeholder in
paint — do NOT invent a broken-image size; Chrome shows
a broken-image icon, Veyra does not render one for img
either). `alt` text is not rendered for img today, so
it is not rendered for the input either (parity).

## §1. Scope

### Tier 1 (must)

1. **Fetch** — `collect_resources` `"input"` arm
   (§0 table). Excludes: missing `type`, `type=text`
   (or any non-image type) with a `src`, empty `src`,
   `javascript:` scheme (the existing scheme check
   below the match covers it — verify the input arm
   flows through it).
2. **Size feed** — `apply_image_sizes` accepts
   input[type=image] (§0 table).
3. **Layout** — shared predicate for "is an image
   element" (img OR input[type=image], type compared
   case-insensitively) used by BOTH `preferred_widths`
   and `intrinsic_replaced_height`. Name it once, use
   it in both places (do not write the tag check twice
   with drift risk).
4. **Paint** — `display.rs` predicate extended (§0
   table); prove the image paints at the input's box
   (see §3).
5. **Step 0 probe (builder's first action, recorded in
   the eval):** measure the CURRENT box of an
   `<input type=image src=100×100>` (expect 0×0) and
   of the sibling `<img>` with the same src (expect
   100×100) via the parent's probe pattern (raw CDP
   `getBoundingClientRect`); confirm the input's `src`
   is NOT fetched today (check `loaded_resources` /
   the network log in the probe — no request for the
   input's URL).

### Tier 2 (land if cheap; otherwise named follow-up)

- **Preload scan** (`scan.rs:181`): collect
  input[type=image] srcs in the byte-level preload
  scan. Correctness does NOT depend on it (the loader
  fetches at load time regardless) — it is an
  optimization only. If the scanner's attribute
  parsing makes this awkward, leave it and record it.

### Explicitly OUT of scope

- `.complete` / `.naturalWidth` / `.src` bindings on
  the input (Chrome has none on inputs; §0).
- Form submission / click-coordinate submission
  (`ismap`, `usemap`, sending x/y on click).
- `alt`-text rendering, broken-image icon rendering.
- Any change to the img path's behaviour (parity is
  the bar; an img regression is a failed milestone).
- M11 hashes must not move.

## §2. Design notes for the builder

- The predicate: `fn is_image_element(dom: &NodeRef) ->
  bool` (or the equivalent shape the codebase prefers)
  — tag `img`, OR tag `input` AND `type` attribute
  `eq_ignore_ascii_case("image")`. It is used in
  `lengths.rs` (layout crate), `layout.rs` (layout
  crate), `lib.rs` (`apply_image_sizes`, engine-api
  crate), and `display.rs` (paint crate) — these are
  FOUR crates, so either duplicate the 3-line check
  per crate (acceptable, it is a leaf predicate) or
  put it on the DOM node type if there is an obvious
  shared home; do NOT create a new shared crate for
  it. The eval must say which was chosen.
- `collect_resources` works on `borrowed.tag_name()`
  (lowercased) + `get_attribute("type")` — the `type`
  value there is the RAW attribute (entity-decoded by
  the tokenizer, same as the `script` arm's `type`
  handling at loader.rs:872). Case-insensitive compare.
- In `preferred_widths`, confirm by reading the code
  that a type=image input (void, no children) reaches
  the img branch: the form-control check runs first
  and must return `None` for it (M55 §2.4 — verify, do
  not assume), then the empty-children arm's img
  branch (extended predicate) returns the decoded
  width. If the order is wrong, fix the order — do not
  add a second size path.
- In `intrinsic_replaced_height`, the early return for
  nodes WITH children does not affect inputs (void).
  The `height` attribute wins, else the intrinsic
  height scaled to the used content width (the existing
  img formula — a CSS-constrained width keeps the
  aspect ratio), else content height.
- Paint: the Image item uses `rect: bb` (the layout
  border box). No paint change beyond the predicate.
  Verify with the display-list unit test precedent
  (`img_with_decoded_image_emits_image_item`,
  display.rs:1380) — add the input analogue.

## §3. Gates (all must be green; builder writes them)

- **Gate 0 — Rust tests.**
  - `collect_resources`: input[type=image] src IS
    collected as `ResourceKind::Image`; input
    type=text with src is NOT; missing type is NOT;
    empty src is NOT; `TYPE=IMAGE` (upper) IS;
    `javascript:` src IS rejected (existing scheme
    check); an img + an input sharing one URL produce
    ONE request (dedup).
  - Layout (veyra-layout, with the test measurer):
    input[type=image] with intrinsic 100×100 → box
    100×100; `width="50"` attr → 50 wide, height
    scaled 50 (aspect kept); CSS `width:80px` wins;
    input[type=image] with NO decoded size (broken
    src) → 0×0, SAME as the sibling img with the same
    broken src (parity, asserted side by side).
  - Paint (display.rs): input[type=image] with a
    decoded image emits an `Image` item at its box
    (analogue of `img_with_decoded_image_emits_
    image_item`); without a decoded image it keeps
    the placeholder (analogue of the img test).
  - `apply_image_sizes` (engine-api): the input's node
    pointer IS in the intrinsic-sizes map for a good
    src, ABSENT for a broken src.
- **Gate 1 — Playwright.** NEW
  `playwright-image-input.mjs`: fixture with a valid
  100×100 PNG (the loader test's valid RGBA 1×1 is
  NOT enough here — use a real 100×100; the M54 Gate 0
  fixture `/page-img.html` pattern or a generated PNG
  in the script — the builder picks, and records the
  choice), a 404 src, a no-src input, `width`/`height`
  attrs, and a CSS-width input — each paired with a
  sibling `<img>` with the same src. Assert
  `boundingBox()` parity img vs input for every case;
  `click()` on the good input does not throw (box is
  visible/clickable); `isVisible()` true for the good
  input, false for the broken/no-src one (0×0 box).
- **Gate 2 — raw CDP.** NEW `cdp-image-input.mjs`:
  same surface via `Runtime.evaluate` (boxes +
  parity) + a screenshot pixel check proving the image
  PAINTS at the input's box (sample the screenshot
  pixels inside the input's rect and assert they match
  the image colour, not the page background — the
  builder picks the exact assertion; a size-only gate
  is NOT enough for this milestone).
- **Regressions (must stay green, unmodified):** Gate 1
  17 scripts, Gate 2 27 scripts, BiDi 4 scripts
  (post-M55 suite). The two NEW gate scripts join the
  suite afterwards (18 + 28). Pay special attention
  to `cdp-preload.mjs` (the preload path — if Tier 2
  lands, its timing behaviour must hold) and
  `playwright-form-size.mjs` / `cdp-form-size.mjs`
  (M55 — the form-control helper must still return
  `None` for type=image).

## §4. Battery + guardrails (parent-verified baselines)

- Post-M55 baselines: **default 1012, real-text 1032,
  no-default (M51 sense) 1012, stub 45, paint 36, bidi
  42, devtools 106.** New tests ADD to the counts; a
  DROP is a regression until proven otherwise.
- **M11 hashes must not move** (style
  `0x6a9085a8656cf962`, flex-grid `0xcb0928bc735737b3`;
  geometry layout-1000 `0x4ce347036db9a169`,
  layout-10000 `0x4b8561e050956a0d`, layout-block
  `0x8c6fc9f7a14434c7`, layout-flex100
  `0xbe223f555cf2551a`, layout-grid10x10
  `0xd91d7e71817466e3`, layout-flex-in-grid
  `0x096f805fbe8b3dbc`).
- **Fuzz 2000/2000, 0 panics** (`./target/release/veyra
  fuzz --iterations 2000 --seed 42`).
- True no-default (`-p veyra-engine-api` alone,
  `--no-fail-fast`): post-M55 baseline **70 passed /
  47 failed** — all failures pre-existing js-dependent
  tests with no `cfg` gate. No new failure class.
- Run suites SEQUENTIALLY on the idle VM (M53 orphan
  lesson: never start a second full run beside one).
- `grep -rn "m56-" crates/` must be 0; no frozen
  script changed.

## §5. Files the builder will most likely touch

- `crates/veyra-resource/src/loader.rs` — `collect_resources`
  `"input"` arm.
- `crates/veyra-resource/src/scan.rs` — Tier 2 preload arm.
- `crates/veyra-engine-api/src/lib.rs` — `apply_image_sizes`
  predicate.
- `crates/veyra-layout/src/lengths.rs` — `preferred_widths`
  predicate; `crates/veyra-layout/src/layout.rs` —
  `intrinsic_replaced_height` predicate.
- `crates/veyra-paint/src/display.rs` — Image-item predicate
  + unit tests.
- `crates/veyra-devtools/tests/client/playwright-image-input.mjs`
  (NEW), `cdp-image-input.mjs` (NEW).
- `docs/IMAGE_INPUT_EVALUATION.md` (NEW) — the eval doc,
  §§1–6 by the builder; parent writes §7.

## §6. Named follow-ups (NOT this milestone)

- Form submission (clicking a submit/image input
  navigates with the form data — needs the whole form
  submission path, which does not exist yet).
- `ismap` / `usemap` click coordinates; `alt`-text
  rendering; broken-image icon rendering.
- Preload-scan support for input[type=image] (if Tier 2
  does not land).
- Select width = longest option + arrow (M55);
  per-type input widths; `datalist`; UA chrome for
  controls; `input[type=image]` `.complete` (Chrome:
  none — do not add it).
