# Veyra Milestone 8 — Implementation Plan (Resource Loader)

Status: in progress (2026-11-07). Verified baseline before M8:
`cargo test` **280/280 green** (M1–M7), `cargo build` zero warnings.
**Do not rewrite M1–M7. Do not start Android/Linux shells. Do not
implement `XMLHttpRequest`, `WebSocket`, storage, or DevTools.**
M8 is exactly what El ordered (2026-11-07, "Gas, lanjut resource
loader") and what `docs/ROADMAP.md` Phase 4 names as the next
milestone: external `<script src>`, external CSS, images, and the
`fetch()` Web API — "the JS engine without it only runs JavaScript
already in the document."

Read first: `docs/JS_EVALUATION.md` (M7 deviations, esp. §8:
`collect_scripts` returns run order, `skipped_external`,
`Engine::set_http_client`, `__veyra_refs` visible),
`crates/veyra-js/src/executor.rs` (`collect_scripts`,
`has_src`, `ScriptEntry`), `crates/veyra-net/src/client.rs`
(`HttpClient` trait, `HttpResponse`, `HyperClient`, `NullClient`),
`crates/veyra-core/src/url.rs` (`VeyraUrl::resolve`),
`crates/veyra-engine-api/src/lib.rs` (`load_html` 528,
`run_scripts` 289, `navigate_network` 487, `external_stylesheets`
415, `computed_styles`), `crates/veyra-paint/src/display.rs`
(placeholders: background-image 955, `<img>` 978),
`crates/veyra-paint/src/raster.rs` (placeholder rect 521),
`crates/veyra-layout/src/inline.rs` (`is_replaced`, 528) and
`lengths.rs` (replaced element with no content, 232),
`docs/NETWORKING_EVALUATION.md` (local test-server harness — REUSE
it, do not build a second one), `docs/COMPATIBILITY.md` (Images:
Not implemented; Fetch: Partial, Rust client only).

## Audit findings (verified 2026-11-07, do not re-assume)

- `<link rel=stylesheet>` is recorded only (`ExternalStylesheet`,
  `Engine::external_stylesheets`) — never fetched. `@import` is
  never fetched either (COMPATIBILITY row).
- External `<script src>` is counted (`skipped_external`) and never
  fetched — proven by the M7 counting-client test.
- `<img>` and `background-image` are solid `#30363D` placeholder
  rects. Layout treats `img` as a replaced element but has no
  intrinsic size (no content → falls back to lengths.rs:232).
- The engine is **synchronous**: `load_html` / `navigate` /
  `run_scripts` all run on the calling thread; M6 networking is
  `block_on` per fetch. M8 keeps that discipline — there is no
  async resource pipeline in M8. A resource load blocks the engine
  while it waits (same as M6 page load). Document this honestly;
  do not claim concurrent loading.
- `HttpClient` is the single fetch seam (`Engine::set_http_client`
  exists for tests). Subresource fetches MUST go through the same
  `HttpClient` the page load used, so the M6 `CookieJar` and
  `MemoryCache` apply automatically. **Check first** whether
  `HyperClient` applies jar/cache internally or whether
  `navigate_network` does it — then reuse exactly that path. Do not
  build a second cookie/cache path for subresources.
- Image decoding: the cargo registry cache contains **only
  `png 0.17.16`** (already a veyra-paint dependency). There is NO
  `image` crate, no `jpeg-decoder`, no `gif`, no `webp` cached.
  Cargo CAN fetch crates.io (proven M6/M7), so fetching is
  possible — the spike decides (below).
- `VeyraUrl::resolve` already resolves relative URLs against a
  base. `<base href>` is NOT supported — document it, do not
  implement it in M8.

## Spike (do this FIRST, record verbatim in `RESOURCE_EVALUATION.md`)

1. **Image decoder crate:** try the `image` crate with
   `default-features = false` + `png`, `jpeg`, `gif`, `webp`.
   Record: exact version that resolves, clean build yes/no,
   build-time cost, and which formats decode. If it builds
   cleanly, use it. If it fails or the cost is unreasonable,
   fall back to **PNG-only via the already-present `png 0.17.16`**
   and record JPEG/GIF/WebP as an M8 gap (not a silent omission).
   Do NOT hand-roll a JPEG decoder. Do NOT add the `image` crate
   with default features (it pulls TIFF, EXR, etc.).
2. **Cache/cookie path:** establish, by reading the code, whether
   `HyperClient` or `navigate_network` owns jar/cache application,
   and confirm a subresource fetch through the same `HttpClient`
   gets ETag/cookie behavior for free. Record the answer.
3. **Background-image collection:** confirm the implementer can
   collect `background-image: url(...)` from
   `Engine::computed_styles()` after the first style pass (the
   style map is available there). If the computed-style value does
   not carry the raw URL in a usable form, record that and use the
   fallback: collect from inline `style` attributes + `<style>`
   text via the existing stylesheet parser. Record which path was
   taken.

If the `image` crate cannot be used AND PNG-only is unacceptable
to the plan, STOP and report — do not silently ship a loader that
decodes nothing.

## Architecture

```
veyra-resource (new crate; depends: veyra-dom, veyra-net, veyra-core [URL],
                image|png [spike decision])
  feature `resources` (default ON)
veyra-engine-api (depends on veyra-resource; feature `resources` default ON, forwarded)
veyra-js (fetch() binding calls into the Engine-provided fetch hook — see below)
veyra-paint / veyra-layout (small extensions only: draw decoded images,
            use intrinsic size — see below)
veyra-cli (adds: `veyra resources`, resource summary in `veyra js`, benches)
```

## veyra-resource — public API contract (exact names; note deviations in docs)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind { Stylesheet, Script, Image }
#[derive(Debug, Clone)]
pub struct ResourceRequest { pub url: String, pub kind: ResourceKind, pub referrer: String /* document URL */ }
#[derive(Debug, Clone)]
pub struct LoadedResource { pub url: String, pub kind: ResourceKind, pub bytes: usize, pub status: u16, pub from_cache: bool }
#[derive(Debug, Clone)]
pub struct ResourceError { pub url: String, pub kind: ResourceKind, pub reason: String } // reason is a short code: "HttpStatus(404)", "Timeout", "TooLarge", "BadContentType", "DecodeFailed", "InvalidUrl", ...
#[derive(Debug, Clone, Default)]
pub struct ResourceStats { pub requested: usize, pub loaded: usize, pub failed: usize, pub from_cache: usize, pub bytes_total: usize }

pub struct ResourceLoader { ... }
impl ResourceLoader {
    pub fn new(client: Box<dyn HttpClient>) -> Self; // the SAME client the Engine uses
    pub fn set_max_resources(&mut self, n: usize);          // default 64 per document
    pub fn set_max_bytes_per_resource(&mut self, n: usize); // default 5 MiB
    pub fn set_max_bytes_total(&mut self, n: usize);        // default 32 MiB
    pub fn collect(doc: &Document, base_url: &str) -> Vec<ResourceRequest>;
    // ^ document order: <link rel=stylesheet>, <script src>, <img src>,
    //   background-image urls from computed styles (see spike §3).
    //   Duplicate URLs are fetched ONCE per document (dedupe by absolute URL + kind).
    //   <base href> ignored (documented). data: URLs are NOT fetched (see below).
    pub fn fetch(&mut self, req: &ResourceRequest) -> Result<LoadedResource, ResourceError>;
    pub fn stats(&self) -> &ResourceStats;
    pub fn errors(&self) -> &[ResourceError];
}
```

**Loading order (the pipeline — this is the core of M8):**
`load_html` / `navigate_network` now run, in order:
1. Parse HTML (unchanged).
2. Collect resources (`ResourceLoader::collect`, document order).
3. Fetch **stylesheets first** (blocking, in document order),
   parse each with `veyra-css`, add to the author sheets in
   document order interleaved with `<style>` elements
   (`collect_author_stylesheets` is extended for this — external
   sheets take their document position, not "all external last").
   A failed stylesheet is recorded in `errors()` and the page
   continues without it.
4. Fetch **scripts** (`<script src>`, classic only; `type=module`
   still skipped and counted) and run the M7 queue with external
   scripts now present: execution order stays plain → defer →
   async, document order within each class (the M7 queue already
   returns run order — external scripts join it; the async timing
   collapse documented in M7 still applies because loading is
   synchronous). A failed script is recorded and skipped; later
   scripts still run.
5. Fetch **images** (`<img src>` + background-image urls) and
   decode them into the image cache (below). A failed/decode-failed
   image keeps its placeholder.
6. Recompute styles, layout, paint, composite as usual (the dirty
   chain already handles this).

**Content-type rules (strict, like a modern browser — record
rejections in `errors()`):**
- Stylesheet: `text/css` only (empty content-type accepted only
  for same-origin; anything else → `BadContentType`).
- Script: `text/javascript`, `application/javascript`,
  `application/x-javascript`, `text/ecmascript` (empty accepted
  only same-origin; anything else → `BadContentType`).
- Image: `image/png`, `image/jpeg`, `image/gif`, `image/webp`
  (only the formats the spike's decoder supports; anything else →
  `BadContentType`).

**Limits (fail closed, never crash, never hang the page):**
- Per-document resource count cap (default 64 — further resources
  skipped, counted in stats, reason `TooManyResources`).
- Per-resource byte cap (default 5 MiB; M6 body cap 10 MiB still
  bounds the underlying fetch) and total cap (default 32 MiB).
- Redirects follow the M6 policy via the shared client (max 5, no
  https→http downgrade). TLS verification always on (M6 rule).
- `data:` URLs are NOT fetched over the network; `data:image/png`
  (base64) MAY be decoded inline if the decoder path makes it
  trivial — otherwise skipped with reason `UnsupportedScheme` and
  documented. Decide in implementation, record the choice.

## Image cache + layout + paint

```rust
// veyra-resource
#[derive(Debug, Clone)]
pub struct DecodedImage { pub width: u32, pub height: u32, pub rgba: Vec<u8> } // RGBA8, row-major
pub struct ImageCache { ... } // keyed by absolute URL; per-Engine (shared across navigations until cleared)
impl ImageCache {
    pub fn get(&self, url: &str) -> Option<&DecodedImage>;
    pub fn insert(&mut self, url: String, img: DecodedImage);
    pub fn clear(&mut self);
    pub fn len(&self) -> usize;
}
pub fn decode_image(bytes: &[u8], content_type: &str) -> Result<DecodedImage, ResourceError>;
```

- `Engine` owns one `ImageCache` (cleared on `Engine::clear_data()`
  — add that method if it does not exist; it clears cache +
  cookies + image cache, for shells/tests).
- **Layout:** `is_replaced` `img` nodes with a decoded image use
  its intrinsic size when no CSS width/height and no width/height
  attributes constrain them (attributes > CSS > intrinsic — the
  standard replaced-element order; `lengths.rs:232` is the place).
  An `img` with no decoded image keeps the M4 fallback.
- **Paint:** display-list `<img>` items carry the image URL; the
  rasterizer draws the decoded RGBA (scaled to the layout box)
  instead of the `#30363D` rect. `background-image` items do the
  same at natural size, repeated (CSS default `repeat`), positioned
  top-left of the background positioning area. `background-size`,
  `background-position`, and `background-repeat: no-repeat` /
  `round` / `space` are NOT in M8 — document them. A missing image
  keeps the M4 placeholder (visible, honest).
- `Engine` additions:
```rust
pub fn loaded_resources(&self) -> &[LoadedResource];
pub fn resource_errors(&self) -> &[ResourceError];
pub fn resource_stats(&self) -> ResourceStats;
pub fn set_max_resources(&mut self, n: usize);
pub fn set_max_resource_bytes(&mut self, n: usize);
pub fn clear_data(&mut self); // cache + cookies + image cache
```

## `fetch()` Web API (veyra-js bindings + Engine hook)

The JS runtime cannot own the HTTP client (it belongs to `Engine`).
Reuse the M7 pattern: `Engine` installs a fetch hook on the
runtime after creating it (like the `mutated` flag polling —
`HostState` gains a fetch handler slot; the binding calls out to
it). The contract:

```rust
// veyra-js (runtime.rs): the binding calls this host hook, which Engine provides.
pub type FetchHook = Rc<dyn Fn(&str, &str) -> Result<FetchResult, String>>; // (url, method) -> result or error string
pub struct FetchResult { pub status: u16, pub headers: Vec<(String, String)>, pub body: Vec<u8>, pub final_url: String }
```

- `fetch(input, init?)` → `Promise<Response>`. `input` is a URL
  string (a `URL` object is also accepted — see below); `init`
  in M8 supports only `method` (default `GET`) and `headers`
  (a plain object of string→string). Any other `init` field is
  ignored (documented). Method other than `GET` → the promise
  rejects with a `TypeError` (POST/PUT/DELETE are M9+ — document).
- **Same-origin only in M8.** A cross-origin `fetch()` rejects
  with `TypeError("cross-origin fetch not supported")`. This is
  fail-closed, NOT a CORS bypass: CORS preflight / `Access-Control-
  Allow-Origin` handling is NOT implemented in M8 — document it
  as the next step, do not claim CORS support. Same-origin is
  computed against the document URL (scheme + host + port).
- **Sync-under-the-hood, async-to-JS:** the hook performs the
  fetch synchronously (M6 `block_on`, same client, same cache/
  cookies/redirect/TLS rules) and the binding resolves the
  Promise through the microtask queue, so `await fetch(...)` and
  `.then(...)` work with correct JS ordering (callbacks run on
  `drain_jobs`/`tick_js`, never inline). Document this honestly:
  no concurrent in-flight fetches in M8; a fetch blocks the
  engine while waiting.
- `Response`: `ok`, `status`, `statusText`, `url` (final URL),
  `headers` (a `Headers` object with `get(name)` / `has(name)`),
  `text()` → `Promise<string>`, `json()` → `Promise<any>` (via
  Boa's `JSON.parse`; a parse failure rejects). `arrayBuffer()`,
  `blob()`, `formData()`, `clone()` are NOT in M8 — document.
  A network failure rejects with `TypeError` (never a fake
  `Response`).
- **`URL` object (minimal, needed by fetch):** `new URL(url[,
  base])` with readable `href`, `protocol`, `host`, `hostname`,
  `port`, `pathname`, `search`, `hash`, `toString()`. Backed by
  `VeyraUrl`. `URL.createObjectURL` / `revokeObjectURL` are NOT
  in M8.
- `XMLHttpRequest` and `WebSocket` are NOT in M8 (still
  `ReferenceError` — keep the M7 negative tests green).

## Security (non-negotiable, test the negative cases)

- TLS verification always on; no downgrade redirects; same
  redirect/body caps as M6 (the shared client enforces them).
- `fetch()` same-origin only (above). A page must not be able to
  use `fetch()` to read another origin — test it.
- Resource URLs are resolved against the document URL only;
  `javascript:` URLs in `src`/`href` are never fetched (reason
  `UnsupportedScheme`).
- Decoders run on untrusted bytes: the image fuzz (below) must
  prove no panic on random input. A decode failure is a
  `ResourceError`, never a crash.
- Caps (count/bytes/total) are enforced even for same-origin
  resources — a malicious page cannot OOM the engine by declaring
  10,000 images.

## Tests (all must pass; do not weaken M1–M7 tests)

- `veyra-resource` unit tests: URL resolution (relative, absolute,
  `..`, query, fragment, invalid → error), dedupe (same URL twice
  = one fetch), content-type gating (each kind, good + bad),
  caps (count, per-resource bytes, total), error recording (404,
  timeout via a hanging test server, bad content-type, decode
  failure on garbage bytes), cache reuse (second fetch of the same
  URL with the counting client = 0 extra fetches when the M6 cache
  says fresh).
- `veyra-engine-api` tests (`tests/resources.rs`, local test
  server — reuse the M6 harness): page with external CSS →
  computed style changes AND pixels change (the stylesheet
  actually applies); external script → DOM mutation + runs in
  document order relative to inline scripts (marker test);
  external script 404 → page still renders, error recorded, later
  scripts still run; `<img>` PNG decodes → layout uses intrinsic
  size + composite PNG contains the image pixels (decode the PNG
  independently, as M7 did); background-image → painted;
  `fetch()` same-origin → `await` + DOM mutation renders fetched
  content (the ROADMAP Phase 4 exit test); `fetch()` cross-origin
  → promise rejects `TypeError`; `fetch()` 404 → `Response.ok ==
  false`, `status == 404` (not a rejection); `new URL(...)` fields;
  `XMLHttpRequest` still `ReferenceError`; no-network build →
  external resources skipped + recorded, inline scripts still run,
  page renders.
- Fuzz (all **release**): `resource-fuzz` 2,000 iterations
  (random URLs / headers / bodies into the loader → never panic);
  `image-fuzz` 2,000 iterations (random bytes into
  `decode_image` → never panic); re-run `js-fuzz` 100, `net-fuzz`
  100, `composite-fuzz` 100 as regression.
- Benchmarks: extend `veyra bench` with a resource section
  (release, median of 7, local server): page load with 10
  subresources (cold vs cache-warm), PNG decode (100×100 and
  1000×1000), JPEG decode (same sizes, if the spike enables it),
  `fetch()` round-trip same-origin, external-script page vs
  inline-script page.

## CLI

- `veyra resources <file.html|url>` — loads the page (local file
  or http(s) URL via the Engine) and prints a table: each resource
  (kind, URL, status, bytes, cached?) + errors + stats. Exit 0
  even when resources fail (failures are printed, not fatal);
  exit 1 only on page load/parse failure.
- `veyra js <file.html>` — unchanged behavior, plus a resource
  summary (loaded/failed counts) printed after the console output.
- `veyra resource-fuzz [--iterations N] [--seed S]`,
  `veyra image-fuzz [--iterations N] [--seed S]`.

## Docs to update (in the same work)

- New `docs/RESOURCE_EVALUATION.md`: spike outcomes (image crate
  version + build result, cache/cookie path answer,
  background-image collection path), coverage table, test/fuzz/
  bench numbers, known gaps (no modules, no `@import` fetch, no
  `background-size`/`position`, no CORS, no POST fetch, no XHR/
  WebSocket, synchronous loading blocks the engine, no `<base>`).
- `docs/ARCHITECTURE.md`: resource pipeline order, image cache,
  fetch hook, sync-loading model.
- `docs/ROADMAP.md`: Phase 4 M8 checked with date + numbers; the
  next milestone named (shells are still blocked by environment —
  say so; the next *engine* step after M8 is the implementer's
  recommendation in the evaluation doc, not a silent decision).
- `docs/COMPATIBILITY.md`: Images → Partial (decoded formats
  listed exactly), Fetch → Partial (JS `fetch()` + `URL` listed,
  same-origin only, no CORS), Networking row updated (subresources
  now fetched).
- `docs/ENGINE_DECISIONS.md`: append §17 (image crate choice +
  why, sync loading model, same-origin fetch, strict MIME rules,
  caps).
- `docs/BENCHMARKS.md`: resource bench numbers (real only).
- `README.md`: M8 status line.

## Verification before reporting

`cargo build` (zero warnings), `cargo test` (all green, old 280 +
new), `cargo test --no-default-features -p veyra-engine-api
-p veyra-resource -p veyra-js` (resources inert, tests green),
`cargo test --features real-text -p veyra-paint` (still green),
`veyra resource-fuzz --iterations 2000` (**release**),
`veyra image-fuzz --iterations 2000` (**release**),
`veyra bench` (release, resource section), `veyra resources`
smoke on a hand-built local page (external CSS + external JS +
PNG image + a `fetch()` call — verify the CSS applies in pixels,
the script mutates the DOM, the image decodes in the composite
PNG, and the fetched content renders). Report ONLY measured
numbers. If something is not implemented, say so in the docs and
the final message — never claim it.
