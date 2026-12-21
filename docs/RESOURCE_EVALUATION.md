# Resource Evaluation (Milestone 8, 2026-11-07)

External stylesheets, external scripts, images and the JS `fetch()`
API, wired into Veyra Core: the resource loader fetches
subresources through the same HTTP client, cache and cookie jar as
navigation, decodes images into the paint pipeline, and hands the
JS engine a same-origin `fetch()` hook. This document records the
spike outcome verbatim, what was built, what was measured, every
deviation from `docs/M8_PLAN.md`, and every gap that is still open.
Nothing here is claimed beyond what a test or a measurement proves.

## 1. Spike outcome

### 1a. Image decoder crate — `image` 0.25.10, accepted

Scratch crate `~/image-spike` (kept outside the repo). Resolved
and built cleanly on rustc 1.99.1 with
`default-features = false` + features `png`, `jpeg`, `gif`,
`webp`: **image 0.25.10** (first build 2m18s, incremental 3.6s).
Decoders actually resolved (from `Cargo.lock`):

| Format | Decoder crate | Version |
| --- | --- | --- |
| PNG | `png` | 0.17.16 |
| JPEG | `zune-jpeg` | 0.5.15 |
| GIF | `gif` | 0.14.2 |
| WebP | `image-webp` | 0.2.4 |

Spike program: PNG/JPEG/GIF/WebP 2×2 encode→decode round-trips
OK in 425 µs; garbage/truncated bytes → `Err` (no panic); RGBA
pixel correct. **Decision: use `image` 0.25.** No hand-rolled JPEG
decoder. The PNG-only fallback (`png 0.17.16` alone) was not
needed; JPEG/GIF/WebP are real gaps only in the sense of §9, not
as missing decoders.

(Note: an earlier spike-program attempt failed to compile with
E0308/E0599 — the encode-call signature needed `.into()` for
`ExtendedColorType`. That attempt was superseded by the successful
spike run recorded above; the failure was in the spike harness,
not in the `image` crate.)

### 1b. Cache / cookie path — the `HyperClient` owns them

`HyperClient` owns its cookie jar and cache internally:
`fetch_with_cache` → `state.fetch_async` applies cache lookup,
revalidation, cookies and redirects; `navigate_network` just calls
`http_client.fetch`. Subresource fetches through the same
`HttpClient` therefore get ETag/cookie behavior for free. **No
second cookie/cache path exists** — the loader holds an
`Rc<RefCell<Box<dyn HttpClient>>>` shared with the `Engine` and
with the `fetch()` hook, so all three see the same jar, cache and
client replacement (`Engine::set_http_client` swaps the inner
`Box`, not the `Rc`).

### 1c. Background-image collection — computed style, two phases

`ComputedStyle::get_str("background-image")` returns
`CssValue::Url(raw)` directly — no stylesheet re-parsing is
needed. But it only exists after the first style pass, so images
are collected in two phases: `<img src>` from the DOM at collect
time, `background-image` from computed styles after stylesheets
load. (Verified live by a debug test: `.bg{background-image:
url(/bg.png)}` parsed correctly; a div that initially showed only
the inline-style URL was correct cascade behavior — inline style
beats the class rule — the test expectation was wrong, not the
engine.)

## 2. What was built

New crate **`veyra-resource`** (`loader.rs` 964 lines, `image.rs`
316, `cache.rs` 88, `lib.rs` 36):

- `ResourceLoader` — collects (`collect_resources`,
  `collect_background_images`, `same_origin`) and fetches
  (`fetch`, `fetch_api`) with caps: 64 resources per document,
  5 MiB per resource, 32 MiB total. `ResourceStats` counts
  requested / loaded / failed / from-cache / bytes. Failures are
  `ResourceError { url, kind, reason }` — recorded, never fatal.
- `decode_image` — selects the decoder by **content-type, never
  magic bytes**; pixel cap `MAX_DECODED_PIXELS = 16_777_216`
  (4096×4096 = 64 MiB RGBA) against zip bombs; GIF first frame
  only. `decode_data_image` / `parse_data_image` for
  `data:image/*;base64,...` with a hand-written strict base64
  decoder (~30 lines, now public as `decode_base64` so benches
  and tests can embed binary fixtures without a new dependency).
- `ImageCache` — per-`Engine`, `Rc<DecodedImage>`, `intrinsic_size`,
  `entries` (URL → image map for the paint engine).

Pipeline in `Engine::load_subresources` (synchronous, in order):
external stylesheets → external script sources → first style pass
→ images (`<img>` + `background-image`, deduped by URL) → decoded
sizes into layout, decoded pixels into paint. Then `run_scripts`
runs inline + external scripts in document order
(plain → defer → async, as in M7).

- **Layout** (`veyra-layout`): `LayoutNode.intrinsic_size`,
  `build_layout_tree_with_intrinsic` / `layout_document_with_intrinsic`
  / `LayoutEngine::set_intrinsic_sizes` — the map is keyed by
  **DOM-node pointer**, never by URL, so layout never resolves
  URLs. Sizing order: **CSS > attributes > intrinsic > fallback
  (0)** — height follows the aspect ratio when width is
  CSS-constrained.
- **Paint** (`veyra-paint`): `DisplayItem::Image { rect, image:
  Rc<DecodedImage>, repeat }`; `<img>` → non-repeating item scaled
  to its layout box; `background-image` → tiling item at natural
  size; missing image keeps the M4 `#30363D` placeholder.
  `PaintEngine::set_images` / `set_base_url`. The rasterizer
  rebuilds the tiny-skia pixmap from decoded RGBA on every
  rasterization — no pixmap cache yet (perf note for
  `PAINT_EVALUATION.md` §11).
- **JS** (`veyra-js`): `fetch(input, init?)` + minimal `URL`
  (href/protocol/host/hostname/port/pathname/search/hash +
  `toString()`). `fetch()` resolves against the document URL,
  enforces same-origin (scheme+host+effective port, fail-closed —
  no document URL means every fetch rejects), GET only (other
  methods → `TypeError`), and any HTTP status is a `Response`
  (`ok`/`status`/`statusText`/`url`/`headers` + `text()`/`json()`),
  never a rejection. Promises settle via `Promise.resolve` /
  `Promise.reject` statics (verified present in Boa 0.22). The
  hook is `FetchHook = Rc<dyn Fn(&str, &str, &[(String, String)])
  -> Result<FetchResult, String>>`, installed by `Engine::setup_js`
  and backed by `ResourceLoader::fetch_api` (same client/cache/
  cookies/redirect/TLS as navigation, no content-type gate, byte
  caps enforced, stats untouched). External `<script src>` runs
  from fetched sources via `collect_scripts_with_sources` (sources
  keyed by resolved absolute URL; missing source or unresolvable
  `src` → counted in `skipped_external`).
- **Style** (`veyra-style`): `AuthorSheet` (`Inline` /
  `External`) + `collect_author_stylesheets_ordered` — an external
  sheet takes its **document position**, not "all external last".
  `Engine::computed_styles` replaces the `External` entry with
  the fetched + parsed sheet (skipping non-matching `media`).
- **Net** (`veyra-net`): `HttpClient` gains `fetch_raw` (returns
  the response even for 4xx/5xx — `fetch()` needs a 404's status
  + body, not an error), `fetch_with_headers` /
  `fetch_raw_with_headers` (default impls delegate, so
  `NullClient` and test doubles keep working), `clear_data`.
  `HyperClient::fetch_async` refactored to
  `(url, use_cache, raw, extra_headers)`; raw non-2xx reads the
  body with cap and returns `Ok` without caching.
- **CLI** (`veyra-cli`): `veyra resources <file.html|url>`
  (table kind/URL/status/bytes/cached + errors + stats; exit 0
  even when resources fail, 1 only on load/parse failure),
  resource summary in `veyra js`, `veyra resource-fuzz`,
  `veyra image-fuzz`, resource section in `veyra bench`.
  `dump_item` in the CLI now prints `DisplayItem::Image`.

## 3. Coverage — what M8 actually implements

| Feature | Status | Evidence |
| --- | --- | --- |
| External stylesheet (`<link rel=stylesheet>`) | Done | `tests/resources.rs`: external CSS paints `#box` blue in pixels; document-order sheets |
| External script (`<script src>`) | Done | `tests/resources.rs`: external script mutates DOM in document order; 404 recorded, later scripts run |
| `<img>` decode + intrinsic size | Done | PNG/JPEG/GIF/WebP via `image` 0.25; `tests/resources.rs`: decoded Image item, centre pixel (127,127,128) |
| `background-image` | Done | `tests/resources.rs`: inline-style background-image becomes a tiling Image item |
| `data:` images | Done | `decode_data_image`; CLI smoke: `data:image/png` loads (789 B, status 200) |
| JS `fetch()` same-origin | Done | `tests/resources.rs`: async IIFE fetches JSON and renders it (ROADMAP Phase 4 exit test); 404 is a `Response` (`ok:false`, `status:404`) |
| JS `URL` (minimal) | Done | fields + relative resolution + default-port hiding; `hash` always `""` (VeyraUrl drops fragments at parse — documented, not faked) |
| Caps (64 / 5 MiB / 32 MiB) | Done | enforced in loader; `resource-fuzz` asserts them |
| `clear_data()` | Done | HTTP cache + cookies, image cache, per-document records; page re-renders with placeholders |
| No-network build | Done | `tests/resources_no_network.rs`: 3 external resources recorded as failed, inline script runs, placeholder painted |
| `XMLHttpRequest` / `WebSocket` / `localStorage` / `navigator` / `history` | Not implemented | still `ReferenceError` (test kept) |

## 4. Test results

`cargo test` (default build): **322 passed, 0 failed** — baseline
280 kept green, +42 new:

| Suite | Result |
| --- | --- |
| `veyra-resource` (unit) | 16/16 (15 loader/cache/image + `fetch_api_returns_any_status_and_enforces_caps`) |
| `veyra-layout` | 33/33 (+4 intrinsic-size tests) |
| `veyra-paint` | 35/35 — lib 8/8, display 17/17 (+3 Image items), raster 10/10 |
| `veyra-js` | 35/35 (+9: URL fields/resolution, fetch same-origin/text/json/headers, 404-as-Response, cross-origin + non-GET + no-hook rejections, executor external sources) |
| `veyra-engine-api` integration | `tests/resources.rs` 10/10, `tests/js.rs` 8/8, all other suites green |
| `veyra-engine-api` no-network | `tests/resources_no_network.rs` 1/1 (`--no-default-features --features js,skia,resources`) |
| `cargo test --features real-text -p veyra-paint` | 40 passed (9 lib + 17 display + 14 raster) |
| `cargo test --no-default-features -p veyra-engine-api -p veyra-resource -p veyra-js` | 63 passed, resources inert |

`cargo build` (default): 0 warnings. The two warnings in the
`real-text` build are pre-existing (deprecated
`ttf_parser::Face::from_slice` in `veyra-layout`, unused `mut`
in a raster test) and pre-date M8.

One M7 test changed its premise (not weakened): `tests/js.rs`
`external_script_src_is_skipped_and_never_fetched` →
`external_script_fetch_failure_does_not_stop_page` — in M8 the
external script **is** fetched (one attempt, refused by the
counting client, recorded in `resource_errors()`), and the later
inline script still runs. The counting client still proves the
wiring (a direct fetch increments the counter).

## 5. Fuzz results (release binary, `target/release/veyra`)

| Fuzzer | Iterations | Panics | Slowest iteration |
| --- | --- | --- | --- |
| `resource-fuzz` (random HTML → `collect_resources`; random status/CT/body via stub client → `ResourceLoader::fetch`) | 2,000 × 2 parts = 4,000 | **0** | 7,785 µs (#318) |
| `image-fuzz` (random bytes → `decode_image`; random `data:` URLs → `decode_data_image`) | 2,000 × 2 parts = 4,000 | **0** | 13,008 µs (#92) |
| `js-fuzz` (regression) | 100 × 2 = 200 | **0** | 32,095 µs (#57) |
| `net-fuzz` (regression) | 100 | **0** | 1,461 µs (#0) |
| `composite-fuzz` (regression) | 100 | **0** | 116,335 µs (#13) |

Debug smoke before the release run: `resource-fuzz` 50 and
`image-fuzz` 50, both 0 panics.

## 6. Benchmarks (release, median of 7, local server)

`veyra bench`, resource section (local `127.0.0.1` server, a floor,
not internet performance). Page: 1 stylesheet + 1 script + 8
images (100×100 PNG, 789 B each).

| Measurement | Result |
| --- | --- |
| `res` page-cold (fresh engine per run, 10 subresources) | **4.62 ms** |
| `res` page-warm (same engine, HTTP + image cache warm) | **2.89 ms** |
| `res` png-decode-100 (100×100) | **0.11 ms** |
| `res` png-decode-1000 (1000×1000) | **3.49 ms** |
| `res` jpeg-decode-100 (100×100) | **0.11 ms** |
| `res` jpeg-decode-1000 (1000×1000) | **5.32 ms** |
| `res` fetch-roundtrip (fresh engine, async IIFE fetches `/data.json`, `tick_js` drains) | **1.92 ms** |
| `res` page-external-js (10 subresources, cold) | **4.36 ms** |
| `res` page-inline-js (same page, inline script, no subresources, cold) | **1.46 ms** |

Note on the last two rows: they do not measure "external vs
inline script" alone — the external page also loads 1 stylesheet
+ 8 images, so the ~2.9 ms gap is the whole subresource pipeline
(cold fetch + parse + decode), not the script fetch. The honest
comparison is page-cold (4.62 ms) vs page-inline-js (1.46 ms):
subresources cost ~3.2 ms cold on loopback for this page.

## 7. CLI smoke test (`veyra resources`, local HTTP server)

Hand-built page served by `python3 -m http.server` on
`127.0.0.1:8901` (external CSS + external JS + PNG image + a
`fetch()` call):

```
$ veyra resources http://127.0.0.1:8901/index.html
page: http://127.0.0.1:8901/index.html
title: Smoke
kind        url                                     status    bytes cached
Stylesheet  http://127.0.0.1:8901/style.css            200       78 no
Script      http://127.0.0.1:8901/app.js               200       56 no
Image       http://127.0.0.1:8901/img.png              200      789 no
stats: requested=3 loaded=3 failed=0 from_cache=0 bytes=923
```

The four claims, verified:

- **External CSS applies in pixels** — `tests/resources.rs`
  (`external_css_applies_in_pixels`: `#box` paints blue
  (0,0,255)); independently confirmed by decoding the CLI's
  composite PNG: pixel (20,40) = rgb(0,0,255).
- **External script mutates the DOM** —
  `tests/resources.rs` (`external_script_mutates_dom_in_document_order`:
  `#t` reads `'external'`); `veyra resources` shows `app.js`
  200.
- **Image decodes in the composite PNG** —
  `tests/resources.rs` (`external_image_decodes_and_paints`:
  centre pixel (127,127,128)); independently confirmed: the
  CLI composite PNG (800×600, 27,761 bytes, decoded with the
  `image` crate in a scratch program) has pixel (50,109) =
  rgb(127,127,128).
- **Fetched content renders** — `tests/resources.rs`
  (`fetch_same_origin_renders_fetched_content`, the ROADMAP
  Phase 4 exit test: `#t` becomes `{"msg":"fetched"}`).

Also observed in the smoke: `veyra js` on a local file reports
the M8 limitation honestly — `file://` pages cannot load
subresources (`UnsupportedScheme`), the three failures are
recorded in `resource_errors()`, the page still renders, exit 0.

## 8. Deviations from `docs/M8_PLAN.md`

1. **`LoadedResource` gains additive `body: Vec<u8>` +
   `content_type: String`.** Without them the engine cannot apply
   a stylesheet, run a script, or decode an image. Purely additive.
2. **`collect_resources` returns `(Vec<ResourceRequest>,
   Vec<ResourceError>)`, not just `Vec`.** The plan's signature
   cannot carry skip reasons for `javascript:` / unresolvable
   URLs.
3. **Script MIME accepts `application/ecmascript`** in addition
   to the plan's four, matching M7's inline classic-type list.
4. **`data:` image fetch validates by decoding but returns raw
   base64-decoded bytes as body**, so the engine decodes through
   the normal path.
5. **Sizing order is CSS > attributes > intrinsic > fallback**,
   not the plan's parenthetical "attributes > CSS > intrinsic".
   Attributes are presentational hints; CSS overrides them
   (cascade). `display:block` img still fills available width per
   the engine's existing block model; its height then follows the
   aspect ratio.
6. **`FetchHook` contract is `(url, method, headers)`**, not the
   plan's `(url, method)`. The headers parameter is additive so
   `init.headers` works end-to-end.
7. **Promise settlement uses `Promise.resolve` / `Promise.reject`
   statics**, not the executor design (construct a global Promise
   with an executor storing resolve/reject in `__veyra_refs`).
   Same observable behavior (promise settled before `fetch()`
   returns, `.then`/`await` run on `drain_jobs`), less machinery.
   Verified to exist in Boa 0.22 (`promise/mod.rs`, incl.
   `withResolvers`).
8. **`fetch()` jobs drain during `run_scripts`.** The plan's exit
   test assumed a `tick_js` after load was needed to run the
   `.then` chain; in practice `BoaRuntime` drains jobs after
   script execution, so the mutation is already visible when
   `navigate` returns. `tick_js` remains the public driver for
   timers and is a harmless extra drain. The integration test
   asserts the final state directly.
9. **`decode_base64` is public.** The plan did not name it; it is
   the resource crate's own strict decoder, exposed so benches
   and tests can embed binary fixtures as base64 literals without
   a new dependency. No new crate added for it.
10. **`ImageCache::entries()` and
    `ResourceLoader::record_error()` are public additions** (the
    engine needs the URL → image map for paint, and a way to
    record decode failures in loader stats). Additive, no
    contract change.
11. **A decode failure counts as BOTH `stats.loaded` (fetch OK)
    and `stats.failed` (decode fail).** Defensible: the fetch
    succeeded, the decode did not. Documented here, not hidden.
12. **`veyra-net` `HttpClient` extension was required** by the
    fetch-404 requirement (`fetch_raw`, `fetch_with_headers` /
    `fetch_raw_with_headers`, `clear_data`) — outside the plan's
    "changes outside the new crate" list, recorded here.
13. **M7 test `external_script_src_is_skipped_and_never_fetched`
    changed premise** (see §4) — the plan's "do not weaken
    existing tests" is kept: the test now asserts the M8 behavior
    (fetch attempted once, failure recorded, page continues)
    instead of the M7 behavior (never fetched).
14. **`veyra-cli` gains a `resources` feature** (default ON,
    forwarding to `veyra-engine-api/resources` +
    `veyra-resource/resources`) and a direct `veyra-resource`
    dependency (default-features=false) for the image fuzzer.
    Without it the CLI would build with resources inert (the
    M6 default-feature-leak trap, same pattern as `skia` /
    `network` / `js`).
15. **Bench fixture embedding:** the PNG/JPEG bench fixtures are
    embedded as base64 literals (`crates/veyra-cli/src/
    bench_fixtures/*.b64`, `include_str!`) instead of fixture
    files, decoded at bench start with `decode_base64`. Same
    100×100 / 1000×1000 gradient images as the spike (PNG 789 B
    / 22,734 B; JPEG 1,791 B / 37,148 B).

## 9. Known gaps (not implemented — say so, don't claim otherwise)

- **No modules.** `<script type="module">` and `import` are
  skipped and counted (`skipped_modules`); `import()` is not a
  binding.
- **No `@import` fetch.** Stylesheets fetched by the loader are
  parsed as-is; `@import` rules inside them are not followed.
- **No `background-size` / `background-position` / `background-repeat`.**
  A background image tiles at natural size from the box's
  top-left, always.
- **No CORS.** `fetch()` is same-origin only; cross-origin
  rejects with `TypeError`. Never claim CORS support.
- **No POST fetch.** Non-GET methods reject with `TypeError`.
  No request body, no credentials mode, no redirect control from
  JS (redirects follow the client's policy).
- **No `XMLHttpRequest`, `WebSocket`, `localStorage`,
  `navigator`, `history`, `alert`.** All `ReferenceError`.
- **Synchronous / blocking loading.** The engine is synchronous;
  subresources load one at a time, in order, blocking the page
  load. Never claim concurrent loading. A slow server stalls the
  whole load (bounded by the client's 10 s connect / 30 s total
  timeouts).
- **No `<base>`.** Relative URLs resolve against the document
  URL only; a `<base href>` element is ignored.
- **`srcset` not collected.** Only `src` is fetched for `<img>`.
- **Stylesheet-relative background-image URLs resolve against
  the document URL** (M8 simplification) — a `url()` inside an
  external stylesheet that is meant to be relative to the
  stylesheet's own URL will resolve wrongly when the stylesheet
  lives in a different directory.
- **SameSite stored, not enforced** (carried from M6).
- **Cookie/cache in-memory only** (carried from M6).
- **No `<img>` decode cache across navigations beyond the
  per-`Engine` `ImageCache`** (cleared by `clear_data()`); no
  pixmap cache in the rasterizer (see §2).
- **Dynamic DOM additions after load are not fetched.** A
  `<link>` / `<script src>` / `<img>` appended by a script after
  the initial load is not collected or fetched in M8.
- **No `load` / `DOMContentLoaded` events** (carried from M7),
  so pages cannot observe "all resources finished" from JS.
- **GIF is first-frame only;** no animation. **SVG images are
  not decoded** (`image/svg+xml` is rejected by the content-type
  gate for images).
- **No `srcset`, no `<picture>`, no lazy loading** (`loading`
  attribute ignored — everything loads eagerly).
- **`URL.hash` always `""`** (VeyraUrl drops fragments at parse).
  `URL` has no `searchParams`, no `toJSON`, no static
  `createObjectURL` / `canParse`.

## 10. New dependencies

- **`image` 0.25.10** (optional, behind feature `resources` in
  `veyra-resource`; `default-features = false` + `png`, `jpeg`,
  `gif`, `webp`). Brings in `png` 0.17.16, `zune-jpeg` 0.5.15,
  `gif` 0.14.2, `image-webp` 0.2.4 (plus their transitive deps;
  no `qoi`/`exr`/`tiff`/`jpeg-encoder` — those features are off).
  License note: `image` is MIT/Apache-2.0; decoders are
  MIT/Apache-2.0 / BSD as applicable — same dual-license family
  as the rest of the workspace. No other new dependency in M8.
  (The `base64` 0.22 crate used by the scratch image generator
  is **not** a workspace dependency — the workspace uses its own
  hand-written strict decoder.)
- The `default-features = false` pattern from M6 was applied to
  the `veyra-resource` path deps in `veyra-engine-api` and
  `veyra-cli` (same split-brain trap); verified with
  `--no-default-features` builds + tests for all three crates.

## 11. Next step (implementer's recommendation, not a decision)

The engine now loads, decodes and paints real pages with external
resources — the Phase 4 exit test passes. The next *engine* step
should be **layout hardening for real pages (flexbox/grid)**:
every real page with subresources now renders, and the next thing
it visibly gets wrong is layout, not loading. Shells (Android /
GTK) are still blocked by the environment (no SDK/NDK, no GTK4
in this sandbox), as in M6/M7 — that has not changed.
