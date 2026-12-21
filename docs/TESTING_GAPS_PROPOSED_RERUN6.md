# TESTING GAPS — PROPOSED NEW COMPATIBILITY TESTS (re-run 6, phase 4)

Read-only audit. **This document is a LIST ONLY — no test was built,
no script was edited, no engine code was touched.** Per El's rule
(2026-12-02 20:47, report-first): the list goes to the parent first,
and NO new test is built until El approves the list.

Audit date: 2026-12-03 ~00:05 WIB. Baseline: re-run 6 (all three phases
GREEN vs M160 — matrix 187 / VERIFIED 57, BiDi 22/22 + CDP 22/22,
jscompat 80/0/0 + 6/6).

## §0. How this list was built (method)

1. **Matrix inventory:** `TEST_CAPABILITY_STATE.json` — 187 features:
   VERIFIED 57, IMPLEMENTED 100, PARTIAL 11, NOT_IMPLEMENTED 17,
   BLOCKED 2. The MD (`TEST_CAPABILITY_MATRIX.md`) parses to 188 rows
   — one feature is duplicated there (see §4, H-01).
2. **Suite inventory (what actually ran in re-run 6):** regression
   193 scripts (211 logs, both drivers), raw 16, Gate 3 23, smoke
   22, jscompat 80 checks + 6 cross-path, automation 22 + 22,
   modern probe 11 sites, WPT tree-construction (1,319/1,692),
   fuzz 2000/2000, battery unit tests (1821/1841/1821/66).
   All 245 `.mjs` scripts in the two test dirs were checked against
   the re-run 6 logs: 193 ran in the regression set; the other 52 run
   in the other suites (jscompat, autocompat, raw, Gate 3, smoke,
   probes) or are diag/bench/capture helpers — EXCEPT two scripts
   that run NOWHERE (see §3, D-01/D-02).
3. **Cross-check, not column-trust:** the matrix's "Runnable test"
   column is partly stale (verified in 3 cases — see §4, H-02), so
   every IMPLEMENTED row's claimed evidence was checked against the
   suites that actually ran, and the gate scripts were read for what
   they assert (not just that they exist). A row counts as covered
   only when a running suite asserts its behaviour at browser level
   (CDP/BiDi/jscompat), not when a crate unit test exists.
4. **Source audit:** each proposal below cites the implementation
   evidence (file + symbol) proving the feature EXISTS — per El's
   rule, a feature with no code path is NOT a test candidate.

## §1. Probe-coverage context (NOT test proposals)

The modern probe is a probe list, not a test suite — these entries
record coverage context only.

- **Re-run 6 baseline: 11 sites** — example.com, Wikipedia, Hacker
  News, TodoMVC, react.dev, vuejs.org, angular.dev, svelte.dev,
  nextjs.org, developer.mozilla.org, web.dev (11/11 both drivers).
- **12th site (El 2026-12-02 23:53):**
  `freek.dev/3244-this-blog-now-runs-on-laravel-rust` — added to both
  probe scripts + `docs/MODERN_WEB_PROBE.md`. Verified once by parent
  testing 2026-12-03 ~00:02 WIB (log `~/workspace/probe-freek12-logs-v/`):
  **12/12 CDP + 12/12 BiDi**; freek-dev CDP goto 38.499 ms / BiDi
  4.225 ms, title correct, innerText ~4,5k chars, screenshot works;
  pageErrors 2× CDP / 1× BiDi `cannot convert 'null' or 'undefined'
  to object` (site JS, noted not fatal).
- **19 sites (El 2026-12-03 00:04):** + github.com, www.google.com,
  www.reddit.com, www.youtube.com, the-internet.herokuapp.com,
  httpbin.org, demo.playwright.dev/todomvc — added to both probe
  scripts (header: "all 19 sites"). 19-site verification run was in
  progress at audit time (log `~/workspace/probe-19-logs-v/`),
  results reported separately. Re-run 6 baseline stays 11.
- **25 sites queued (El 2026-12-03 00:05):** + 6 Puppeteer docs pages
  (pptr.dev, guides/page-interactions, api/puppeteer.page,
  api/puppeteer.elementhandle, api/puppeteer.keyboard,
  api/puppeteer.mouse). Script edit DEFERRED until the 19-site
  verification finishes (the BiDi process reads the script fresh from
  disk; editing now would contaminate it). 25-site verification
  follows after the 19-site run.

## §2. Proposed new tests (18)

Each entry: what it would test, why it is missing, the matrix row it
covers, priority + one line of reasoning. All 18 test features that
EXIST in source (evidence cited); none requires engine work.

### HIGH

**T-01 — IndexedDB data plane (put/get/delete/cursor/index round-trip).**
What: open a DB, createObjectStore + index in upgradeneeded, put/get/
delete records, openCursor iteration, index.get, transaction commit and
abort behaviour.
Why missing: gate `cdp-indexeddb.mjs` covers only open/upgradeneeded/
success ordering, `databases()` shape, `deleteDatabase`, lower-version
error, and the opaque-origin SecurityError. The full CRUD surface
exists in `veyra-js/src/indexed_db_bindings.rs` (`add`/`put` :2401,
`get` :2457, `delete` :2601, `openCursor` :2676, `index` :2812,
`createObjectStore` :1908, transactions) with ZERO page-level
assertions on the data plane.
Matrix row: `IndexedDB` (PARTIAL). Priority HIGH — the data plane is
the whole point of the API; real scripts use it.

**T-02 — Image decoding via `<img>` (naturalWidth/naturalHeight/complete).**
What: data-URI PNG 1×1 → `naturalWidth` 1, `naturalHeight` 1,
`complete` true; broken data-URI → `naturalWidth` 0, `complete` true
(Failed counts as attempted); HTTP-served JPEG/GIF/WebP via the
fixture server → Loaded.
Why missing: image decoding is PARTIAL with only
`cargo test -p veyra-resource` as evidence; no page-level test asserts
a decoded image. The surface exists: `image 0.25` decodes PNG/JPEG/
GIF/WebP to RGBA8 (`veyra-resource/src/image.rs:1,79-82`),
`decode_data_image` (:111) + `load_images`
(`veyra-engine-api/src/lib.rs:208,1917`); `<img>` exposes `src` /
`complete` / `naturalWidth` / `naturalHeight` (M54,
`veyra-js/src/bindings.rs:2470-2545`; `complete` is true when the URL
is in the tab image-state map as Loaded OR Failed; `naturalWidth` is
the intrinsic width when Loaded, else 0).
Matrix row: Image decoding (PNG/JPEG/GIF/WebP) (PARTIAL). Priority
HIGH — decoding is the feature; smoke only checks text, never pixels.

**T-03 — CSS cascade + inheritance via `getComputedStyle`.**
What: author `<style>` rules apply by specificity (ID > class >
element); `!important` beats a normal rule; an inherited property
(e.g. `color`) flows from parent to child; an inline `style`
attribute beats a stylesheet rule.
Why missing: the element-style gate
(`puppeteer-element-style-bidi.mjs`) asserts only the INLINE `style`
proxy and `getComputedStyle` reflecting INLINE writes — no gate
asserts a `<style>` rule applying. `getComputedStyle` exists
(`veyra-js/src/runtime.rs:244,1080,1946`, M37) and is already used by
the calc/element-style/five-gaps gates, so the harness is ready.
Matrix rows: Cascade, Inheritance, Stylesheet collection.
Priority HIGH — every Playwright script reading computed styles
depends on the cascade working through a real stylesheet.

**T-04 — CSS `var()` + custom properties via `getComputedStyle`.**
What: `var(--x)` resolves from `:root` and from element scope;
fallback is used when the property is unset; a reference cycle falls
back instead of hanging/throwing.
Why missing: `var()` resolution exists
(`veyra-style/src/computed.rs:201` `resolve_var()`, fallback + cycle
guard, depth-limited) with only `cargo test -p veyra-style` as
evidence; zero page-level assertions.
Matrix rows: Custom properties (`--*`), `var()` resolution.
Priority HIGH — custom properties are the standard theming mechanism;
the cycle guard is exactly the kind of behaviour that must be pinned.

**T-05 — `IntersectionObserver` direct behaviour.**
What: initial entry delivered SYNCHRONOUSLY inside `observe()` with
real numbers (target border box ∩ live viewport); non-null `root` →
`TypeError`; `rootMargin`/`threshold` accepted-but-ignored; `takeRecords()`
returns `[]`; `unobserve`/`disconnect` then re-`observe` delivers a
fresh initial entry; NO re-delivery on scroll (documented deviation —
pin it, don't hide it).
Why missing: minimal IO exists (`veyra-js/src/intersection.rs`, M67)
and Puppeteer's `page.click` depends on it indirectly
(`scrollIntoViewIfNeeded` → IO), but no gate asserts IO directly —
the matrix's cited "Gate `puppeteer-*` click scripts" is indirect use,
not coverage; the only other mention is in the modern-probe scripts.
Matrix row: `IntersectionObserver` (PARTIAL). Priority HIGH — the
deviations (sync delivery vs Chrome's task queue, ignored
rootMargin/threshold, no re-delivery) are explicitly documented in the
source and must be pinned before any script relies on them.

**T-06 — `@media` evaluation with a resized viewport.**
What: a `@media (max-width: 500px)` rule applies after
`Emulation.setDeviceMetricsOverride` to a 400 px viewport (assert via
`getComputedStyle`), and stops applying after
`Emulation.clearDeviceMetricsOverride` (back to 800×600).
Why missing: `@media` has only `cargo test -p veyra-css`; the
Emulation arm is REAL (`server.rs:4645`, reads width/height, calls
`actor.resize`) with NO gate calling it. Combines two untested
surfaces in one test.
Matrix rows: `@media`, CDP `Emulation.*` (PARTIAL). Priority HIGH —
`setViewportSize` + media queries are ubiquitous in Playwright
scripts.

### MEDIUM

**T-07 — `Emulation.setDeviceMetricsOverride` / `clearDeviceMetricsOverride`
standalone.**
What: set viewport to 400×300, assert via `Page.getLayoutMetrics` /
a `100vw` element's rect; clear the override, assert back to the
engine default 800×600.
Why missing: real arms (`server.rs:4645` set, `:4690` clear) with no
gate calling either. (T-06 asserts the @media consequence; this one
asserts the resize itself.)
Matrix row: CDP `Emulation.*` (PARTIAL). Priority MEDIUM-HIGH.

**T-08 — Layout geometry: flex row + grid columns via
`getBoundingClientRect`.**
What: a flex row's children have increasing x-positions in DOM order
with the declared gap; grid items land in their declared columns.
Why missing: the raf-rect gate (`cdp-raf-rect.mjs`) asserts only that
`getBoundingClientRect()` returns a border box; the five-gaps gate
asserts `@supports (display: grid)` only — no gate asserts flex/grid
POSITIONS. Layout engines exist (`veyra-layout/src/flex.rs`,
`grid.rs`).
Matrix row: Layout (block/inline/flex/grid). Priority MEDIUM.

**T-09 — `position: sticky` pins as relative.**
What: `getComputedStyle` reports `sticky`; the element's geometry
matches a `relative`-positioned twin; after scrolling the element does
NOT stick (documented deviation — pin it).
Why missing: PARTIAL with NO runnable test at all. Source:
`veyra-layout/src/build.rs:59-61` — "`sticky` is accepted by
validation but not positioned in M3", `Some("sticky") =>
Position::Relative`.
Matrix row: `position: sticky` (PARTIAL). Priority MEDIUM — pins
current behaviour as the baseline for the future sticky milestone.

**T-10 — `<iframe>` parse-only pins.**
What: an `<iframe>` element parses, its `src` attribute is reflected,
`contentDocument`/`contentWindow` are `undefined` (no accessor in
`veyra-js/src/bindings.rs` — grep confirms), and the fixture server
records ZERO requests for the iframe `src` (no sub-frame load).
Why missing: PARTIAL with NO runnable test at all. Source:
`veyra-html/src/tree_builder.rs:52,1940` — parsed as a raw-text
element; "no nested browsing context, no sub-frame navigation".
Matrix row: `<iframe>` (sub-frame loading) (PARTIAL). Priority MEDIUM
— iframe is chain item 24; the test gives that future milestone a
baseline.

**T-11 — `@import` never fetched / never applied.**
What: a stylesheet with `@import` — the importing sheet's own rules
apply, the imported sheet's rules do NOT apply, and the fixture server
records ZERO requests for the import URL.
Why missing: PARTIAL with NO runnable test at all. Source: the parser
produces `CssRule::Import { url, media }`
(`veyra-css/src/parser.rs:166-177`), but `compiled.rs:84` only applies
`CssRule::Style` for matching and `CssRule::Import` is consumed only
by `to_css()` serialization (`stylesheet.rs:80`) — parsed, stored,
never fetched, never applied.
Matrix row: `@import` (PARTIAL). Priority MEDIUM.

**T-12 — `<template>` simplified-mode pins.**
What: template contents parse as DIRECT children of the `<template>`
element (not a separate content fragment), and `template.content` is
`undefined` (no template handling in `veyra-js/src/bindings.rs`).
Why missing: PARTIAL with NO runnable test at all. Source:
`veyra-html/src/tree_builder.rs:10,44-49` — "no template insertion
modes", "In template" mode simplified.
Matrix row: `<template>` insertion modes (PARTIAL). Priority
MEDIUM-LOW.

**T-13 — DOM paint pixels via screenshot.**
What: render a solid-color div, `captureScreenshot`, decode the PNG
in the test script (Node `zlib` inflate + unfilter, no new deps),
assert the pixel at the div's position is the expected color; assert
a second div's color differs.
Why missing: the screenshot gates (`cdp-screenshot-clip.mjs`,
`playwright-screenshot-mo.mjs`) assert only byte length / clip
params; the canvas gate proves pixel readback works for canvas
(`getImageData` red pixel `255,0,0,255`), but DOM paint has NO pixel
assertion anywhere — smoke checks text only, and the testing rules
state screenshot success ≠ rendering correct. Needs harness work (a
small PNG decoder inside the test script).
Matrix rows: Paint (software raster, tiny-skia), Compositor
(software), CDP `Page.captureScreenshot` (+ clip). Priority MEDIUM.

**T-14 — CDP `Page.createIsolatedWorld`.**
What: create an isolated world, evaluate in it, assert the world has
its own global (`var` set in the isolated world is invisible in the
main world and vice versa).
Why missing: IMPLEMENTED with "Gate 1 scripts" cited, but NO gate
script in either test dir calls `createIsolatedWorld` (grep across
both dirs: zero callers).
Matrix row: CDP `Page.createIsolatedWorld`. Priority MEDIUM.

**T-15 — Concurrent subresource fetch cap (6).**
What: a page loading 10 subresources from the fixture server; the
server counts concurrent connections; assert max concurrent ≤ 6.
Why missing: IMPLEMENTED with only "Probe runs (Wikipedia goto)" as
evidence; the cap is a real behavioural claim with no assertion.
Matrix row: Concurrent subresource fetch (cap 6). Priority MEDIUM-LOW.

### LOW

**T-16 — Text measurement fallback pins.**
What: a span's width grows with font-size (≈2× size → ≈2× width) and
with content length; the same text at the same size measures
identically on repeat (deterministic).
Why missing: the default build has NO real text measurement —
`fontdb` / `rustybuzz` / `ttf-parser` are optional behind the
`real-text` feature, DEFAULT OFF (`crates/veyra-layout/Cargo.toml:12-21`);
the fallback is a deterministic per-char advance
(`veyra-layout/src/text.rs:152`, "every char advances `advance_em *
font_size`"). Only `cargo test -p veyra-layout` exists. NOTE: assert
the FALLBACK, not shaping — shaping is not in the default build.
Matrix row: Text measurement / shaping (PARTIAL). Priority LOW-MEDIUM.

**T-17 — XPath Tier-1 subset boundary.**
What: `document.evaluate` with a pattern outside the Tier-1 subset
behaves as documented (throws or returns empty — read the Tier-1
scope from `veyra-js/src/xpath.rs` first; do not guess it).
Why missing: the `cdp-xpath.mjs` gate is thorough for Tier 1
(snapshot + iterator + single-node + scalar + ANY_TYPE + all 10
`XPathResult` constants + `xpath=` selector engine), but the subset
BOUNDARY is unpinned.
Matrix row: XPath 1.0 (PARTIAL). Priority LOW.

**T-18 — `Emulation.setEmulatedMedia` + `setFocusEmulationEnabled` acks.**
What: `setEmulatedMedia` with `print` errors (unsupported media),
with `screen`/`` acks; `setFocusEmulationEnabled` acks with `{}`.
Why missing: real arms (`server.rs:4795` media — errors on
non-`screen`; `:4778` focus — returns `Ok((json!({}), vec![]))`)
with no gate calling either. (Could fold into T-07 as extra checks.)
Matrix row: CDP `Emulation.*` (PARTIAL). Priority LOW.

## §3. Dormant existing tests (harness items, NOT new tests)

These scripts exist but run in NO suite. The parent decides: wire in
or confirm superseded — do not build anything new here.

- **D-01 — `raw-bidi-locate-nodes.mjs`** (`crates/veyra-bidi/tests/client/`).
  Evidence: no log in `~/workspace/testcap6-logs-v/` or
  `~/workspace/m160-logs-v/`; not in `run-raw.sh`'s 16 scripts.
  Likely superseded by `puppeteer-locate-nodes-bidi.mjs` (runs in
  regression) + `raw-locate-nodes-xpath-bidi.mjs` (runs in raw).
  Verify the overlap, then wire in or delete.
- **D-02 — `raw-bidi-test.mjs`** (same dir). Evidence: same — no log
  anywhere, not in `run-raw.sh`. Likely superseded by the autocompat
  path scripts (`autocompat-bidi-path.mjs`, 22 checks, runs in
  phase 2). Verify the overlap, then wire in or delete.

## §4. Matrix hygiene (not test proposals — fix when the matrix is next edited)

- **H-01 — `MutationObserver` is duplicated in the matrix** (lines 45
  and 168, both IMPLEMENTED) — that is why the MD parses to 188 rows
  while `TEST_CAPABILITY_STATE.json` has 187; the JSON dedupes it.
  A third row, `MutationObserver cross-realm` (line 334), is VERIFIED
  and is a distinct row. Keep one plain-`MutationObserver` row.
- **H-02 — Stale "Runnable test" column (verified in 3 cases):**
  `innerText` cites only `cargo test -p veyra-js`, but
  `cdp-innertext.mjs` + `playwright-innertext.mjs` run in regression;
  Response handling cites only `cargo test -p veyra-resource`, but
  `raw-network-response-bidi.mjs` runs in raw; SVG element creation
  cites only `cargo test -p veyra-js`, but `puppeteer-svg-bidi.mjs` /
  `cdp-svg.mjs` run in regression. (Other rows may be stale too — the
  column was not exhaustively re-checked.)

## §5. Deliberately NOT proposed

Per El's testing rules (test only what exists; a missing feature is
not a test failure), none of these is a test candidate.

- **Parked (do not touch until El revives them):** M79 (Playwright-
  protocol native), fault isolation (needs per-tab/process
  architecture), Bab IV thesis measurements, DNS (Pi-hole),
  `document.write` / `page.setContent` → M161 (parked until 2026-12-03
  after the daily research).
- **Not implemented — no code path, a test would fail by design:**
  Shadow DOM, service worker, WASM, WebGL, `<base>`, `srcset`,
  RTL/bidi, `document.write`/`remove()`, the FETCH side of `@import`,
  sub-frame LOADING for `<iframe>` (only the parse-only pin T-10 is
  proposed), template insertion modes (only the simplified-mode pin
  T-12), sticky POSITIONING (only the lays-out-as-relative pin T-09),
  binary WebSocket frames delivered to JS — binary frames are DROPPED
  by design (`WsInbound::Binary`, `veyra-net/src/ws_client.rs:77-81`;
  "M83 unlocks binary"; counted in `binary_dropped`, never delivered
  as there is no `Blob`/`ArrayBuffer` yet), and the 17
  NOT_IMPLEMENTED matrix rows in general.
- **BLOCKED (outside the engine):** Playwright attaching to an
  arbitrary BiDi endpoint (Playwright 1.65.0 limitation, recorded
  gap); CDP cross-driver sandbox read.
- **Already covered — no duplicate proposed:** jscompat 80 checks +
  6 cross-path (incl. all of F1–F4 + G2, the two no-cors checks, and
  the M160 N1 change), automation 22 + 22 (incl. F1–F3, ax gate 44/44,
  userContext 12/12, ariaSnapshot cross-check 9/9), regression 193,
  raw 16, Gate 3 23, smoke 22, modern probe (§1), WPT
  tree-construction, fuzz 2000/2000, battery unit tests. In
  particular: XPath/document.evaluate (thorough `cdp-xpath.mjs`
  gate), Canvas 2D (pixel assertions via `getImageData` in the canvas
  gate), Range/Selection/TreeWalker (`cdp-selection.mjs`), scrolling
  (M88 gates), form submission (M66), history API (jscompat F +
  history gates), storage (jscompat F + M49), WebSocket text echo
  (jscompat F + WS gates), crypto/fetch-companions/URL (fetch-
  companion gates), CORS tiers 1–3 (cors-fetch 32/32 + 31/31, XHR
  92/92), credentials (9/9 both), import maps / import.meta.resolve /
  cross-origin modules (jscompat B), table/label IDL + mutations +
  live collections + meter/progress/output (M154–M159 gates),
  `location.pathname` sync (M160 gate 10/10), Accessibility tree
  (44/44), `Page.captureScreenshot` clip params, `Page.getLayoutMetrics`,
  `Runtime.callFunctionOn` + `returnByValue`, cookies (M42/M64),
  interception (M60/M61), auth Basic + Digest (M64/M68 + M146).

## §6. Suggested order (if El approves)

1. T-01 (IndexedDB data plane) + T-02 (image decoding) — the two
   biggest untested API surfaces with real user-visible behaviour.
2. T-03 + T-04 + T-06 (cascade, var(), @media) — the CSS core; T-07
   (viewport override) rides with T-06.
3. T-05 (IntersectionObserver) — Playwright click depends on it.
4. T-09 + T-10 + T-11 + T-12 (sticky / iframe / @import / template
   pins) — cheap behaviour pins for documented deviations.
5. T-08 (flex/grid geometry) + T-13 (DOM paint pixels) + T-14
   (createIsolatedWorld) — medium effort, real coverage.
6. T-15 + T-16 + T-17 + T-18 — small, fill the remainder.
7. D-01/D-02 — verify superseded, then wire in or delete (harness
   decision, not new tests).

---
*Audit only. No test file was written, no script was edited, no engine
code was changed. Awaiting El's approval of this list before any test
is built.*

## Parent verification (testing side, re-run 6 phase 4 — 2026-12-03 ~00:10 WIB)

Parent-verified from source + the re-run 6 logs, independently of the
auditor's report-back.

- **Only one file written by the auditor:** `docs/
  TESTING_GAPS_PROPOSED_RERUN6.md` (21,117 bytes). Files changed in
  the repo since the audit started are exactly six: this doc + five
  edits by the parent / the testing parent (the two probe scripts'
  7-site addition, `playwright-wikipedia.mjs` timeout 10_000 →
  30_000, `docs/MODERN_WEB_PROBE.md`, `docs/
  JAVASCRIPT_COMPATIBILITY_RESULTS.md` parent-verification section).
  No test file, no script, no engine code touched by the auditor.
- **Count: 18 proposals, T-01–T-18**, counted from the doc.
  `TEST_CAPABILITY_STATE.json` independently: 187 total — VERIFIED
  57, IMPLEMENTED 100, PARTIAL 11, NOT_IMPLEMENTED 17, BLOCKED 2 —
  exactly the auditor's numbers.
- **Spot-checks, all from source (every citation the parent checked
  held, except the two corrections below):**
  - T-01: IndexedDB methods at the cited lines
    (`createObjectStore` :1908, `add`/`put` :2401, `get` :2457,
    `delete` :2601, `openCursor` :2676, `index` :2812); the gate
    `cdp-indexeddb.mjs` has 0 `put`/`openCursor` assertions.
  - T-02: `image.rs` decodes PNG/JPEG/GIF/WebP to RGBA8;
    `bindings.rs:2470+` exposes `src`/`complete`/`naturalWidth`.
  - T-03: the element-style gate uses `getComputedStyle` 3× and
    asserts NO stylesheet rule (0 `<style>` references).
  - T-04: `resolve_var` at `computed.rs:201`, depth-limited.
  - T-05: `intersection.rs` exists (23,710 B).
  - T-06/T-07: Emulation arms at `server.rs:4645` (set) / `:4690`
    (clear); zero gate callers (only chromium-bidi library
    internals in `node_modules`).
  - T-08: `flex.rs` + `grid.rs` exist; the raf-rect gate asserts
    only a border-box return.
  - T-09: `build.rs:59-61` — sticky accepted, treated as
    relative (exact quote).
  - T-10: no `contentDocument`/`contentWindow` accessor in
    `bindings.rs`.
  - T-12: `tree_builder.rs:10,44-49` — no template insertion
    modes, contents parsed as direct children; no template
    handling in `bindings.rs`.
  - T-13: the canvas gate asserts a red pixel via `getImageData`
    (:157); the screenshot gates assert byte length / clip only.
  - T-14: zero Veyra gate callers of `createIsolatedWorld`
    (only chromium-bidi internals).
  - T-15: `MAX_CONCURRENT_FETCHES: usize = 6` at `client.rs:886`.
  - T-16: `FixedMeasurer` deterministic fallback (`text.rs`);
    `real-text` optional (`Cargo.toml:20-21`).
  - T-17: `xpath.rs:34` Tier-1 scope doc; `cdp-xpath.mjs` exists.
  - T-18: `setEmulatedMedia` arm at `server.rs:4795`,
    `setFocusEmulationEnabled` at `:4778`.
  - D-01/D-02: both scripts exist; 0 occurrences in
    `run-raw.sh` and no logs in the testcap6 / m160 log dirs.
  - H-01: `MutationObserver` duplicated at matrix lines 45 + 168
    (both IMPLEMENTED); line 334 is the distinct VERIFIED
    cross-realm row.
  - H-02: the `innerText` row (line 46) cites only `cargo test
    -p veyra-js`, but `reg-cdp-innertext.mjs.log` +
    `reg-playwright-innertext.mjs.log` exist in phase 1.
  - §1 probe context matches the record: 12/12 verification
    (`probe-freek12-logs-v`), 19-site run in progress
    (`probe-19-logs-v`), 25 queued with the edit deferral.
- **Two minor corrections (do not change the list):**
  1. T-11's citation `compiled.rs:84` is wrong — there is no
     `compiled.rs` in `veyra-css/src`. The correct evidence is
     `stylesheet.rs:128` (matching pushes only `CssRule::Style`)
     and `stylesheet.rs:80` (`CssRule::Import` consumed only by
     `to_css()` serialization). Substance confirmed; fix the
     citation when the doc is next edited.
  2. §0's script inventory counts 245 `.mjs` files; the parent
     counts 246 (120 devtools + 126 bidi). The 193 + 52
     accounting implies 245 — one script is unaccounted for in
     §0. Minor; it does not affect any proposal.
- **Verdict: phase 4 VERIFIED.** The list is sound: 18 proposals,
  every one testing a feature that exists in source (evidence
  cited and spot-checked); the deliberately-NOT-proposed list
  correctly excludes the parked items, the not-implemented
  features (including binary WebSocket frames, dropped by design
  per `ws_client.rs`), and the BLOCKED items. Nothing was built.
  Awaiting El's approval of the list before any test is built.
