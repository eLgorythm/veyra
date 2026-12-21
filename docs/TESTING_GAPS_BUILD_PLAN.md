# BUILD PLAN — 18 new compatibility tests (re-run 6, phase 4 follow-up)

El approved **"Gas semua 18 tes"** (2026-12-03 00:18 WIB, via the
parent's widget). Build all 18 tests proposed in
`docs/TESTING_GAPS_PROPOSED_RERUN6.md` (§2, T-01–T-18), in the §6
suggested order. Plus the doc's two harness items (D-01/D-02) and two
matrix hygiene fixes (H-01/H-02).

## 0. Baseline & rules (binding)

- **Binary:** the M160 binary, `target/debug/veyra`, sha256
  `3f9070e2714330dbb204f9122b3929e7992a1f758295a789d4205fe90e6160e1`
  (debug; release `5332bcac…`). **Do NOT rebuild the binary** —
  no `cargo build`, no `cargo test` against the engine crates.
  Verify the sha before the first gate run; if it does not match,
  STOP and report.
- **El's testing rules (full force):** audit first per test — the
  feature must exist in source (evidence is cited in the phase-4
  doc; re-check it before writing the test); test only what exists;
  NO mocks; NEVER change the engine to pass a test; DEFERRED is not
  PASS/FAIL; VERIFIED only from a test that actually passes. If a
  gate FAILS, that is a finding — record it, do not soften the
  expectation and do not touch the engine.
- **Two corrections from the parent verification** (written at the
  end of the phase-4 doc — use the CORRECT versions):
  1. T-11's citation `compiled.rs:84` is WRONG — there is no
     `compiled.rs` in `veyra-css/src`. Correct evidence:
     `stylesheet.rs:128` (matching pushes only `CssRule::Style`)
     + `stylesheet.rs:80` (`CssRule::Import` consumed only by
     `to_css()` serialization).
  2. §0's script count is **246**, not 245 (120 devtools + 126
     bidi).
- **Sequencing (hard):** the parent's 36-site one-off probe
  verification is RUNNING now (log `~/workspace/probe-36-logs-v/`).
  Writing test scripts may start immediately, but **do NOT run any
  heavy suite (cargo build/test, gate runs) alongside that probe**
  — the binary could get clobbered and the machine has 1.5 cores.
  Before the FIRST gate run, verify the probe has finished: no
  `veyra` process running AND both probe logs have 36 `"site":`
  lines. If it is still running, wait and re-check (sleep in
  increments); if it has not finished after ~30 minutes of
  waiting, report back with the scripts written and the gates
  pending — do not run gates against a live probe.
- **Do NOT touch:** the probe scripts
  (`playwright-modern-probe.mjs`, `puppeteer-modern-probe-bidi.mjs`),
  the probe log dirs, `run-battery.sh` / `run-regressions.sh`
  (except D-01/D-02 wiring below — and only that), the engine
  source (no `.rs` changes, no exceptions).
- **Do NOT wire the 18 new tests into `run-regressions.sh`** (or
  any suite driver). They are standalone gates in the two test
  dirs, following the existing naming conventions
  (`cdp-*.mjs` in `crates/veyra-devtools/tests/client/`,
  `puppeteer-*-bidi.mjs` in `crates/veyra-bidi/tests/client/`).
  Wiring them into the regression set moves the baseline (193) —
  that is a separate parent decision; flag it in the report.
- **Re-use the existing harness:** the fixture server pattern the
  regression/jscompat scripts already use (127.0.0.1 fixture
  server); the existing gate script shapes (JSON `{"ok":true}`
  summaries, per-check PASS lines in stderr, exit 0 = all pass).
  No new dependencies. T-13's PNG decode must be done inside the
  test script with Node `zlib` (no new deps).

## 1. The 18 tests (in §6 order)

Per test: what to assert, the evidence (already verified by the
auditor + spot-checked by the parent — re-check before writing),
the driver. Full specs are in the phase-4 doc §2; the notes below
are the build decisions.

### Group 1 — biggest untested API surfaces

- **T-01 IndexedDB data plane.** Assert: open a DB,
  `createObjectStore` + index in `upgradeneeded`, `put`/`get`/
  `delete` round-trip, `openCursor` iteration, `index.get`,
  transaction commit and abort behaviour. Evidence:
  `veyra-js/src/indexed_db_bindings.rs` (`createObjectStore`
  :1908, `add`/`put` :2401, `get` :2457, `delete` :2601,
  `openCursor` :2676, `index` :2812). The existing gate
  `cdp-indexeddb.mjs` covers only open/upgradeneeded/success
  ordering, `databases()` shape, `deleteDatabase`, lower-version
  error, opaque-origin SecurityError — and has 0 `put`/
  `openCursor` assertions. Drivers: **both** (new gate per
  driver; the CDP one extends the existing IndexedDB gate
  family, the BiDi one is new).
- **T-02 Image decoding via `<img>`.** Assert: data-URI PNG 1×1
  → `naturalWidth` 1, `naturalHeight` 1, `complete` true; broken
  data-URI → `naturalWidth` 0, `complete` true; HTTP-served
  JPEG/GIF/WebP via the fixture server → Loaded. Evidence:
  `veyra-resource/src/image.rs` (decodes PNG/JPEG/GIF/WebP to
  RGBA8), `decode_data_image` (:111), `load_images`
  (`veyra-engine-api/src/lib.rs:208,1917`); `<img>` exposes
  `src`/`complete`/`naturalWidth`/`naturalHeight`
  (`veyra-js/src/bindings.rs:2470-2545`; `complete` is true when
  the URL is in the tab image-state map as Loaded OR Failed;
  `naturalWidth` is the intrinsic width when Loaded, else 0).
  Drivers: **both**.

### Group 2 — CSS core

- **T-03 CSS cascade + inheritance via `getComputedStyle`.**
  Assert: author `<style>` rules apply by specificity (ID >
  class > element); `!important` beats a normal rule; an
  inherited property (e.g. `color`) flows parent → child; an
  inline `style` attribute beats a stylesheet rule. Evidence:
  `getComputedStyle` exists (`veyra-js/src/runtime.rs:244,1080,
  1946`, M37). The element-style gate asserts only the INLINE
  style proxy — no gate asserts a `<style>` rule applying.
  Drivers: **both**.
- **T-04 CSS `var()` + custom properties via `getComputedStyle`.**
  Assert: `var(--x)` resolves from `:root` and from element
  scope; fallback is used when unset; a reference cycle falls
  back instead of hanging/throwing. Evidence:
  `veyra-style/src/computed.rs:201` `resolve_var()` (fallback +
  cycle guard, depth-limited). Drivers: **both**.
- **T-06 `@media` evaluation with a resized viewport.** Assert:
  a `@media (max-width: 500px)` rule applies after
  `Emulation.setDeviceMetricsOverride` to a 400 px viewport
  (assert via `getComputedStyle`), and stops applying after
  `Emulation.clearDeviceMetricsOverride` (back to 800×600).
  Evidence: `@media` (`veyra-css`); the Emulation arm is real
  (`server.rs:4645`, reads width/height, calls `actor.resize`).
  Driver: **CDP only** — BiDi has no viewport-override arm.
- **T-07 `Emulation.setDeviceMetricsOverride` /
  `clearDeviceMetricsOverride` standalone.** Assert: set
  viewport to 400×300, assert via `Page.getLayoutMetrics` / a
  `100vw` element's rect; clear, assert back to the engine
  default 800×600. Evidence: real arms (`server.rs:4645` set,
  `:4690` clear) with no gate calling either. (T-06 asserts the
  @media consequence; this one asserts the resize itself.)
  Driver: **CDP only**.

### Group 3 — Playwright click depends on it

- **T-05 `IntersectionObserver` direct behaviour.** Assert:
  initial entry delivered SYNCHRONOUSLY inside `observe()` with
  real numbers (target border box ∩ live viewport); non-null
  `root` → `TypeError`; `rootMargin`/`threshold`
  accepted-but-ignored; `takeRecords()` returns `[]`;
  `unobserve`/`disconnect` then re-`observe` delivers a fresh
  initial entry; NO re-delivery on scroll (documented deviation
  — pin it, don't hide it). Evidence:
  `veyra-js/src/intersection.rs` (M67); Puppeteer's
  `page.click` depends on it indirectly (`scrollIntoViewIfNeeded`
  → IO), but no gate asserts IO directly. Drivers: **both**.

### Group 4 — cheap behaviour pins for documented deviations

- **T-09 `position: sticky` pins as relative.** Assert:
  `getComputedStyle` reports `sticky`; the element's geometry
  matches a `relative`-positioned twin; after scrolling the
  element does NOT stick (documented deviation — pin it).
  Evidence: `veyra-layout/src/build.rs:59-61` — "`sticky` is
  accepted by validation but not positioned in M3",
  `Some("sticky") => Position::Relative`. Drivers: **both**.
- **T-10 `<iframe>` parse-only pins.** Assert: an `<iframe>`
  parses, its `src` attribute is reflected,
  `contentDocument`/`contentWindow` are `undefined` (no accessor
  in `veyra-js/src/bindings.rs` — grep confirms), and the
  fixture server records ZERO requests for the iframe `src` (no
  sub-frame load). Evidence:
  `veyra-html/src/tree_builder.rs:52,1940` — parsed as a raw-text
  element; "no nested browsing context, no sub-frame navigation".
  Drivers: **both**.
- **T-11 `@import` never fetched / never applied.** Assert: a
  stylesheet with `@import` — the importing sheet's own rules
  apply, the imported sheet's rules do NOT apply, and the
  fixture server records ZERO requests for the import URL.
  Evidence: the parser produces `CssRule::Import { url, media }`
  (`veyra-css/src/parser.rs:166-177`), but matching only pushes
  `CssRule::Style` (**`stylesheet.rs:128`** — NOT
  `compiled.rs:84`, that file does not exist) and
  `CssRule::Import` is consumed only by `to_css()`
  serialization (**`stylesheet.rs:80`**). Drivers: **both**.
- **T-12 `<template>` simplified-mode pins.** Assert: template
  contents parse as DIRECT children of the `<template>` element
  (not a separate content fragment), and `template.content` is
  `undefined` (no template handling in `veyra-js/src/
  bindings.rs`). Evidence: `veyra-html/src/tree_builder.rs:10,
  44-49` — "no template insertion modes", "In template" mode
  simplified. Drivers: **both**.

### Group 5 — medium effort, real coverage

- **T-08 Layout geometry: flex row + grid columns via
  `getBoundingClientRect`.** Assert: a flex row's children have
  increasing x-positions in DOM order with the declared gap;
  grid items land in their declared columns. Evidence:
  `veyra-layout/src/flex.rs`, `grid.rs`. The raf-rect gate
  asserts only that `getBoundingClientRect()` returns a border
  box; the five-gaps gate asserts `@supports (display: grid)`
  only. Drivers: **both**.
- **T-13 DOM paint pixels via screenshot.** Assert: render a
  solid-color div, `captureScreenshot`, decode the PNG in the
  test script (Node `zlib` inflate + unfilter, no new deps),
  assert the pixel at the div's position is the expected color;
  assert a second div's color differs. Evidence: the screenshot
  gates assert only byte length / clip params; the canvas gate
  proves pixel readback works for canvas (`getImageData` red
  pixel `255,0,0,255`), but DOM paint has NO pixel assertion
  anywhere. Drivers: **both**.
- **T-14 CDP `Page.createIsolatedWorld`.** Assert: create an
  isolated world, evaluate in it, assert the world has its own
  global (`var` set in the isolated world is invisible in the
  main world and vice versa). Evidence: IMPLEMENTED with "Gate 1
  scripts" cited, but NO gate script calls
  `createIsolatedWorld` (only chromium-bidi library internals
  in `node_modules`). Driver: **CDP only**.

### Group 6 — small, fill the remainder

- **T-15 Concurrent subresource fetch cap (6).** Assert: a page
  loading 10 subresources from the fixture server; the server
  counts concurrent connections; assert max concurrent ≤ 6.
  Evidence: `MAX_CONCURRENT_FETCHES: usize = 6`
  (`veyra-net/src/client.rs:886`). Driver: **CDP** (the cap is
  engine-level, not protocol-level; one driver proves it — note
  that in the results doc).
- **T-16 Text measurement fallback pins.** Assert: a span's
  width grows with font-size (≈2× size → ≈2× width) and with
  content length; the same text at the same size measures
  identically on repeat (deterministic). Evidence: the default
  build has NO real text measurement — `fontdb` / `rustybuzz` /
  `ttf-parser` are optional behind the `real-text` feature,
  DEFAULT OFF (`crates/veyra-layout/Cargo.toml:12-21`); the
  fallback is a deterministic per-char advance
  (`veyra-layout/src/text.rs:152`, "every char advances
  `advance_em * font_size`"). NOTE: assert the FALLBACK, not
  shaping — shaping is not in the default build. Drivers:
  **both**.
- **T-17 XPath Tier-1 subset boundary.** Assert:
  `document.evaluate` with a pattern outside the Tier-1 subset
  behaves as documented (throws or returns empty — read the
  Tier-1 scope from `veyra-js/src/xpath.rs` first; do not guess
  it). Evidence: the `cdp-xpath.mjs` gate is thorough for Tier 1
  but the subset BOUNDARY is unpinned. Drivers: **both**.
- **T-18 `Emulation.setEmulatedMedia` +
  `setFocusEmulationEnabled` acks.** Assert: `setEmulatedMedia`
  with `print` errors (unsupported media), with `screen`/``
  acks; `setFocusEmulationEnabled` acks with `{}`. Evidence:
  real arms (`server.rs:4795` media — errors on non-`screen`;
  `:4778` focus — returns `Ok((json!({}), vec![]))`) with no
  gate calling either. (May fold into T-07 as extra checks, but
  keep the assertions in the results doc either way.) Driver:
  **CDP only**.

## 2. Harness items (not new tests — parent decision in the doc)

- **D-01 `raw-bidi-locate-nodes.mjs`** and **D-02
  `raw-bidi-test.mjs`** (`crates/veyra-bidi/tests/client/`).
  Verify the overlap first: D-01 vs
  `puppeteer-locate-nodes-bidi.mjs` (runs in regression) +
  `raw-locate-nodes-xpath-bidi.mjs` (runs in raw); D-02 vs the
  autocompat path scripts (`autocompat-bidi-path.mjs`, 22 checks).
  Read all three scripts before deciding. If a dormant script is
  genuinely superseded → DELETE the file and record why. If it
  covers something distinct → wire it into `run-raw.sh` (the raw
  suite driver, currently 16 scripts) and run it. Document the
  decision per script in the results doc.
- **H-01/H-02 matrix hygiene** — fix when the matrix is next
  edited, and this build IS that edit: remove the duplicate
  plain-`MutationObserver` row (matrix lines 45 + 168, both
  IMPLEMENTED — keep one; line 334 `MutationObserver
  cross-realm` is VERIFIED and stays); fix the 3 stale
  "Runnable test" citations (innerText → add
  `cdp-innertext.mjs` + `playwright-innertext.mjs`; Response
  handling → add `raw-network-response-bidi.mjs`; SVG element
  creation → add `puppeteer-svg-bidi.mjs` / `cdp-svg.mjs`).
  After H-01 the MD should parse to 187 rows (matching
  `TEST_CAPABILITY_STATE.json`).

## 3. Deliverables

1. The 18 gate scripts (per driver as specified above), in the
   two test dirs, following existing naming + output conventions.
2. `docs/TESTING_GAPS_BUILD_RESULTS.md` — per test: what was
   built, gate result per driver (exit code + pass counts from
   the logs), any failure (with the log evidence — a failure is a
   finding, not a reason to change the engine), the D-01/D-02
   decisions, and a note that wiring the 18 into the regression
   set is an open parent decision.
3. `docs/TEST_CAPABILITY_MATRIX.md` + `docs/
   TEST_CAPABILITY_STATE.json` updated: flip to VERIFIED the rows
   the new gates actually pass (only where the gate passed — a
   failed gate flips nothing), plus the H-01/H-02 fixes. Keep
   `TEST_CAPABILITY_STATE.json` and the MD in agreement (both
   187 rows after H-01).
4. Log dir `~/workspace/testgaps-build-logs-v/` — one log per gate
   run (both drivers), plus the D-01/D-02 runs. Create the dir
   BEFORE redirecting anything into it.

## 4. What the parent verifies afterwards (do not pre-empt it)

The testing parent independently verifies from the raw logs:
the binary sha, every gate's exit code + pass counts, the
matrix/state flips against the logs, that no `.rs` file changed,
that no suite driver changed except D-01/D-02 wiring, and that no
probe file or log was touched. Report back concisely: what was
built, the per-test gate results, the D-01/D-02 decisions, and
anything that failed or could not be run — with the log paths.
