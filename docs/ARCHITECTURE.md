# Veyra Architecture

**Browser:** Veyra · **Engine:** Veyra Core · **Automation:** Veyra DevTools
**Branding:** Veyra by 0xFND Labs — _A lighter way to explore the web._
**Version:** 0.1.0 (Milestones 1–6) · **Date:** 2026-11-07

## 1. What Veyra is

A Rust-first browser whose rendering engine is implemented by this
repository. Third-party libraries are used only for *isolated* functionality
(HTTP, TLS, image decoding, fonts, JS runtime, …) and never as a complete
rendering engine. See `ENGINE_DECISIONS.md` for the per-library verdicts.

## 2. Layering (strict, bottom-up)

```text
┌─────────────────────────────────────────────────────┐
│ Platform shells (NOT YET BUILT)                     │
│  android/ (Kotlin + JNI)    linux/ (GTK4 + Rust)    │
├─────────────────────────────────────────────────────┤
│ veyra-engine-api   public facade — the ONLY crate   │
│                    platform code may depend on      │
├─────────────────────────────────────────────────────┤
│ veyra-core         Browser, Tab, navigation,        │
│                    history, bookmarks, config       │
├─────────────────────────────────────────────────────┤
│ veyra-html         tokenizer + tree builder          │
│ veyra-dom          Document / Node / Element         │
├─────────────────────────────────────────────────────┤
│ veyra-css          CSS tokenizer/parser/CSSOM/values │
│ veyra-style        matching · cascade · computed     │
├─────────────────────────────────────────────────────┤
│ veyra-net          HTTP(S) client (hyper + rustls),          │
│                    redirect/cookie/cache policy              │
├─────────────────────────────────────────────────────┤
│ (future) layout · paint · compositor — DONE (M3–M5) │
│ (future) js-runtime (Boa behind a trait)            │
│ devtools (Veyra DevTools: CDP server M21 + BiDi     │
│ server M22) — DONE                                  │
└─────────────────────────────────────────────────────┘
```

Rules:

1. A lower crate never imports an upper crate. `veyra-dom` depends on
   nothing; `veyra-html` depends only on `veyra-dom`.
2. Platform code depends only on `veyra-engine-api`, never on engine
   internals directly. `veyra-style` depends on `veyra-css` +
   `veyra-dom`; `veyra-css` depends on nothing; no circular deps.
3. The engine owns HTML parsing, DOM, style, layout, paint, navigation,
   and resource lifecycle. No platform shell re-implements any of that.
4. Every cross-crate boundary is a plain Rust API, not FFI, until the
   Android JNI boundary — which lives in `android/native/` and talks only
   to `veyra-engine-api`.

## 3. Milestone 1 components (implemented)

### 3.1 `veyra-dom`

- `NodeKind`: `Document`, `DocumentType`, `Element`, `Text`, `Comment`.
- `NodeRef = Rc<RefCell<Node>>`; parent is a `Weak` link (no cycles).
- `ElementData`: lower-cased tag name, ordered attribute list
  (duplicates: first wins on lookup, per HTML rules).
- Tree operations: `append_child`, `insert_before`, `remove_child`,
  `replace_child`, `clone_node(deep)`. All detach/re-parent correctly and
  keep `parent` pointers consistent.
- Traversal: depth-first descendants, `get_element_by_id`,
  `get_elements_by_tag_name`, `get_elements_by_class_name`, and a minimal
  single-component selector (`tag`, `.class`, `#id`, `tag.class`) used
  only as a query convenience — **not** a CSS engine.
- Serialization: `outer_html` / `text_content` with correct escaping
  (`&`, `<`, `>`, `"` in attributes; raw-text elements serialize raw).
- Events (architecture, minimal): `Event` (`type`, `bubbles`,
  `cancelable`, `default_prevented`) and per-node listener lists with
  `add_event_listener` / `remove_event_listener` / `dispatch_event`.
  Dispatch runs target phase then bubbles to ancestors. Capture phase,
  `stopPropagation`, and `MutationObserver` are **not** implemented yet
  (see §6).

### 3.2 `veyra-html`

Hand-written, dependency-free, WHATWG-*inspired* (not WHATWG-complete):

- **Tokenizer** (`tokenizer.rs`): states for data, tags, attributes
  (double/single/unquoted), comments, doctype, bogus comments, and
  character references (`&amp; &lt; &gt; &quot; &apos; &nbsp;` +
  decimal/hex numeric refs). Emits `Token`s, never panics on malformed
  input; diagnostics are collected, not fatal.
- **Tree builder** (`tree_builder.rs`): stack of open elements, insertion
  modes (before-html → before-head → in-head → after-head → in-body →
  after-body), implied `html`/`head`/`body`, void elements, raw-text
  (`script`, `style`) and RCDATA (`title`, `textarea`) handling,
  auto-closing for `p`, `li`, `dt`/`dd`, `tr`/`td`/`th`,
  `option`/`optgroup`, and head-element routing. End tags close the
  nearest matching open element.
- **Quirks mode**: set when the doctype is missing or legacy; stored on
  the `Document`.
- **Fragment parsing**: `parse_fragment(html, context_tag)` returns the
  child nodes that would be produced inside the context element.

### 3.3 `veyra-core`

- `Browser`: owns tabs, active tab, history, bookmarks, config.
- `Tab`: id, URL, title (derived from `<title>` after load), document,
  loading flag.
- `Navigation`: `navigate(url)` validates and classifies the URL.
  `about:blank`, `veyra:home`, and `data:text/html,…` load content
  locally. Since Milestone 6, `http(s)` loads over the network
  through `Engine::navigate_network` (feature `network`, default
  ON); without the feature it returns
  `NavigationError::NetworkNotImplemented` instead of pretending to
  fetch. Back/forward/reload/stop operate on a real history stack
  (`History`, index-based).
- `Config`: homepage, default search engine (template URL), private
  mode, DevTools off by default (no listener exists until the
  CLI starts `veyra devtools` [CDP, port 9222] or `veyra bidi`
  [BiDi, port 9223] — opt-in, loopback only), user-agent string placeholder.
- `BookmarkStore`: in-memory CRUD (persistence is Phase 3).

### 3.4 `veyra-engine-api`

`Engine` wraps `Browser` and is the single entry point for embedders:
`Engine::new(config)`, `load_html(url, html)`, `navigate(url)`,
`document_title()`, `outer_html()`, `text_content()`, plus `EngineInfo`
(branding: `Veyra Core 0.1.0`, `Veyra by 0xFND Labs`).

### 3.5 `veyra-css` (Milestone 2)

Hand-written, dependency-free CSS Syntax Level 3 tokenizer
(`tokenizer.rs`: idents, functions, at-keywords, hashes, strings/bad
strings, URLs/bad URLs, numbers/percentages/dimensions, comments,
escapes incl. U+FFFD replacement, CDO/CDC), typed values (`value.rs`:
`CssValue`, `Color`, `LengthUnit`, `parse_color`), selector AST +
parsing (`selector.rs`, no regex, no matching), and CSSOM + parser
(`stylesheet.rs`/`parser.rs`: `Stylesheet`, `CssRule`, `StyleRule`,
`Declaration`, `CssStyleDeclaration`, `!important`, `@media`/
`@import`/`@font-face`/`@supports`/unknown at-rules, error recovery
with `CssError` list). `@media` is parsed, not evaluated (only
empty/`all`/`screen` apply — see `CSS_EVALUATION.md`).

### 3.6 `veyra-style` (Milestone 2)

Selector matching (`matching.rs`, right-to-left, element siblings only
for structural pseudo-classes), properties (`properties.rs`:
`PropertyId`, initial values, typed `validate_value`, shorthand
expansion for margin/padding/border/background/font), cascade
(`cascade.rs`: origin/importance rank, specificity, source order),
computed styles (`computed.rs`: `StyleEngine`, `StyleMap`,
`ComputedStyle`, `var()`/custom-property resolution with cycle
detection, inheritance, UA stylesheet, `collect_author_stylesheets`
— `<link rel="stylesheet">` recorded, never fetched).

### 3.7 `veyra-engine-api` (Milestone 2 additions)

Re-exports CSS/style types and adds `Engine::style_engine()`,
`computed_styles()` (cached; recomputes only when dirty or the
document root changed), `computed_style_for(node)`,
`external_stylesheets()`, `parse_stylesheet(css)`, and
`mark_styles_dirty()` for shells after direct DOM mutation.
`load_html`/`navigate` mark styles dirty. Invalidation is at
document-load granularity in M2: DOM tree ops do not notify the
engine (documented gap, Phase 2 follow-up).

### 3.8 `veyra-layout` (Milestone 3)

Own layout engine, no Taffy: geometry (`geometry.rs`: `Px`,
`LayoutPoint/Size/Rect`, `EdgeSizes`, `BoxModel`), lengths
(`lengths.rs`: unit resolution, font-size keywords, preferred
widths), tree building (`build.rs`: `display:none` skipped,
anonymous blocks/flex items, `display:contents` splice,
whitespace-only runs dropped), block layout + margin collapsing
(`layout.rs`, incl. `LayoutEngine` cache: doc pointer + style
version + viewport + dirty flag), inline + text layout (`inline.rs`:
greedy line breaking, white-space modes, text-align, baseline,
vertical-align; atoms carry only the font family, not a cloned
`ComputedStyle`). M13 made the inline text chain allocation-free
per atom: `LayoutNode.text` is `Option<Rc<str>>` (one copy per
text node at tree build, shared by the atoms), atoms keep the
source run as `Rc<str>` plus a byte range (`text_start..text_end`)
instead of per-word `String`s, `font_family()` returns `Rc<str>`,
and `InlineFragment` shares the atom's `Rc` + range. Fragment
rects are stored in a flat sorted `Vec<(Vec<usize>, LayoutRect)>`
(binary-search lookup, union-on-duplicate-path semantics);
`frag_insert` pushes `rect.union(rect)` on first insert — that
self-union is NOT the identity in f32 and is load-bearing for
bit-identical geometry (see `INLINE_ALLOC_EVALUATION.md` §4).
DOM `NodeKind::Text(String)` is unchanged (one copy per text
node at tree build remains). Flexbox (`flex.rs`: row/column, wrap, grow/shrink/
basis, justify, align, order, gap), grid layout (`grid.rs`, M9:
explicit/implicit tracks, `fr`/`minmax()`/`repeat()` incl.
auto-fill/fit, sparse auto-placement, alignment,
`inline-grid`), text measurement (`text.rs`:
`TextMeasurer` trait, `FixedMeasurer`, `FallbackMeasurer`, and
`RealFontMeasurer` — fontdb + rustybuzz — behind feature `real-text`,
default off). Geometry lives in the owned layout-tree snapshot, never
in DOM nodes. Layout consumes the `StyleMap` once per pass and never
recomputes styles. M3 also added the missing layout properties to
`veyra-style` only (position/offsets, overflow, box-sizing, min/max,
flex-*, gap, z-index, vertical-align) and one drive-by M2 fix:
unitless zero is a valid `<length>` (`margin:0`).

### 3.9 `veyra-engine-api` (Milestone 3 additions)

Re-exports layout types and adds `Engine::layout(w, h)` /
`layout_with_measurer(w, h, measurer)` (recomputes styles first if
dirty, at most once per call; tree cached), `mark_layout_dirty()`,
`layout_tree()`, and `layout_count()` (rebuild counter for tests).
`load_html`/`navigate` mark both styles and layout dirty.

### 3.10 `veyra-cli`

Diagnostic binary only: `veyra parse <file.html>` prints title, node /
element counts, and serialized DOM. `veyra layout <file.html>`
prints the box tree with geometry; `veyra layout-fuzz` mutation-fuzzes
parse → style → layout. `veyra paint <file.html>` builds the display
list (with `--dump` and `--output out.png`); `veyra paint-fuzz`
mutation-fuzzes parse → style → layout → paint (+ rasterize).
`veyra composite <file.html>` composites a full frame (with
`--scroll <desc>:<x>,<y>`, `--dump-layers`, `--output out.png`);
`veyra composite-fuzz` mutation-fuzzes parse → style → layout →
paint → composite (+ random scrolls). It is not a browser UI.

### 3.11 `veyra-paint` (Milestone 4)

Display lists + software rasterization. `display.rs`: `PaintColor`,
`CornerRadii` (CSS-spec clamping), `Shadow`, `TextRun`, `BorderStyle`,
`Transform` (matrix math, `parse()`, `with_origin()`), `DisplayItem`
(Background, Border, BoxShadow, Text, ImagePlaceholder,
Push/PopClip, Push/PopOpacity, Push/PopTransform), `DisplayList`,
`build_display_list` / `build_display_list_with_shaper`. Paint order
is CSS 2.1 Appendix E simplified: canvas background (html/body
propagation) → negative-z stacking contexts → in-flow blocks (outer
box-shadow before background, then border) → inline
backgrounds/borders then text runs → positioned auto/0 + non-
positioned stacking contexts → positive-z stacking contexts.
`visibility:hidden` emits nothing; `display:none` never reaches
paint. `text.rs`: `TextShaper` trait, `FallbackShaper` (glyph id =
code point, advance 0.5em), `ShapedTextShaper` (rustybuzz) behind
feature `real-text`. `raster.rs`: `Pixmap` (straight RGBA),
`Rasterizer`, `NullRasterizer` (always available, renders nothing),
`TinySkiaRasterizer` (tiny-skia 0.11 + fontdue 0.9, feature `skia`
default ON) + `encode_png`. `paint.rs`: `PaintEngine`, the cached
display list behind a dirty flag (rebuilds only when dirty or the
tree pointer changed). Geometry is never stored in DOM or layout
nodes; the list is built fresh from the layout tree. M4 also added
the paint properties to `veyra-style` only (background-image,
border-radius + longhands, box-shadow, text-shadow, transform,
transform-origin) and two drive-by fixes found by the paint tests:
the new properties had to be added to the hardcoded `all_props` list
in `compute_element`, and `background-image` was missing from
`PropertyId::from_name`.

### 3.12 `veyra-engine-api` (Milestone 4 additions)

Re-exports paint types and adds `Engine::paint()` (display list from
the cached layout tree; never re-runs style/layout when clean),
`Engine::paint_png(w, h) -> Option<Vec<u8>>` (`None` without the
`skia` feature), `mark_paint_dirty()`, `display_list()`, and
`paint_count()` (rebuild counter for tests). `load_html`/`navigate`
mark style + layout + paint dirty.

### 3.13 `veyra-compositor` (Milestone 5)

Layers, damage tracking, frame scheduling, and backends.
`layer.rs`: `Layer` (id, name, node, bounds, items, transform,
opacity, clip, `ScrollState`, children, cached `raster` +
`raster_dirty`), built by one walk of the display list's Push/Pop
markers — opacity groups → opacity layers, non-identity transform
groups → transform layers (identity transforms create NO layer),
PushClip matching a scroll container → scroll layer, other PushClip
→ plain clip layer. Empty layers are dropped. Bounds = union of
item `paint_rect()`s, clamped to the viewport and expanded 1 px,
except scroll layers, whose bounds cover their full scrollable
content so scrolling past the first viewport does not show blank.
`damage.rs`: `DamageTracker` (viewport-intersected rects, merge
overlap/touching rects, collapse to one bounding rect past 32).
`scheduler.rs`: `FrameScheduler` (16_666 µs budget, driven by
explicit instants, no threads/sleeping/vsync) with `FrameReason`
(Requested/Damage/Vsync/Forced). `backend.rs`: `CompositorBackend`
trait (must NOT re-rasterize), `SoftwareBackend` (tiny-skia blits
of each layer's cached pixmap with effective transform, opacity
product, clip mask, scroll offset; feature `skia`, default ON)
and `NullBackend` (always available, blank frames). There is NO
`WgpuBackend` and no `wgpu` feature: the wgpu spike (wgpu 30.0.1)
found no adapter in this sandbox (`NotFound`, active backends
0x0) even with `force_fallback_adapter: true` — see
`docs/COMPOSITOR_EVALUATION.md` §1. `compositor.rs`:
`Compositor` owns layers, damage, scheduler, backend, and one
`TinySkiaRasterizer`. `set_content` rebuilds layers + full damage;
`set_scroll` updates only the offset and damages the clip rect
(no rebuild, no re-rasterization — `rasterized_layers = 0` on
scroll frames, verified in unit, integration, and bench tests);
`composite(now)` returns `None` when no frame is due,
`composite_now()` forces a frame. Rasterization happens in the
compositor, never in the backend. Damage is advisory in M5:
backends composite the full frame. Opacity is applied per layer
at blit time (not group-isolated); clip masks under ancestor
transforms are a bbox approximation. Scroll frames convert each
layer's whole raster to a tiny-skia pixmap (no cropping/tiling),
so scroll cost scales with total scrollable content, not viewport
size (scroll-10000: 526.90 ms) — see
`docs/COMPOSITOR_EVALUATION.md` §6.

### 3.14 `veyra-engine-api` (Milestone 5 additions)

Re-exports compositor types and adds `Engine::composite()`
(scheduler-driven), `composite_now()`, `composite_png(w, h) ->
Option<Vec<u8>>` (`None` without `skia`), `scroll_node(node, x,
y) -> bool`, `request_frame()`, `compositor_stats() ->
(rasterized_total, presented_total, layers)`,
`compositor_backend_name()`, `compositor_layers()`, and
`mark_compositor_dirty()`. `load_html`/`navigate` and
`mark_layout_dirty`/`mark_paint_dirty` also mark the compositor
dirty: the invalidation chain is style → layout → paint →
composite. The compositor is created lazily (software backend
with `skia`, null backend without); with no document it builds
over an empty list/tree at the engine viewport and yields a blank
frame.

### 3.15 `veyra-net` (Milestone 6)

HTTP(S) page loading. `client.rs`: `NetConfig` (connect 10 s, total
30 s, max_redirects 5, max_body 10 MiB, UA `Veyra/0.1 (Veyra Core;
+https://0xfndlabs.my.id)`, cache 100 entries / 20 MiB), `NetError`,
`HttpResponse` (case-insensitive `header()`, `content_type()`,
`text()`/`text_lossy()`), `HttpClient` trait, `NullClient` (every
fetch fails `Io("networking disabled")`), `HyperClient` (one owned
current-thread Tokio runtime; `block_on` per fetch — the sync/async
boundary, see §4), `HyperTransport` + `Transport` trait
(object-safe via `Pin<Box<dyn Future>>`), `classify_client_error`
(walks the error chain through both `source()` and
`io::Error::get_ref()`; timeouts via the caller's
`tokio::time::timeout` wrapper — `legacy::Error` has no
`is_timeout`). `redirect.rs`: redirect policy (scheme check,
HTTPS→HTTP downgrade refused). `cookies.rs`: in-memory `CookieJar`
(domain-suffix, path-prefix, `Secure`-only-on-https, IMF-fixdate
expiry, Max-Age over Expires; SameSite stored, not enforced).
`cache.rs`: in-memory `MemoryCache` (`no-store` never stored,
`no-cache` stored but revalidated, `max-age`/`Expires` freshness,
status 200 only, ETag revalidation, oldest-first eviction). Feature
`network` (default ON); without it only the error types, the policy
modules, and `NullClient` exist. TLS verification is never disabled
in any code path (no `danger_` call in the crate — the self-signed
TLS test exists to prove a bad cert fails). Subresources are fetched
by the M8 resource loader through this same client (see §3.17);
cookies/cache are in-memory only.

### 3.16 `veyra-engine-api` (Milestone 6 additions)

Re-exports `HttpClient`, `HttpResponse`, `NetConfig`, `NetError`,
`NullClient` (always) and `HyperClient` (with `network`). `Engine`
owns `http_client: Box<dyn HttpClient>` and
`last_http_status: Option<u16>`. `Engine::navigate` intercepts
`http(s)` — including search queries, which resolve to a
search-engine `https` URL — and routes them to
`navigate_network`; everything else delegates to
`Browser::navigate`. `navigate_network` fetches, applies the
content-type gate (HTML/XHTML, or no content-type on an HTML-looking
path; anything else is `UnsupportedContentType`), loads the HTML via
`load_html` (so the style → layout → paint → compositor dirty chain
runs), and returns the page title. `http_client()` and
`last_http_status()` are exposed for shells and the CLI. The
content-type gate and the `Network(String)` error shape (not a
wrapped `NetError` — `veyra-core` cannot depend on `veyra-net`)
are recorded in `docs/NETWORKING_EVALUATION.md` §4/§7.

### 3.17 `veyra-cli` (Milestone 6 additions)

`veyra fetch <url> [--output <file>] [--dump-headers] [--no-cache]`
(status, final URL, content-type, body bytes, from-cache; body never
printed to stdout), `veyra navigate <url>` (final URL, HTTP status,
title, body bytes), `veyra net-fuzz` (random URL strings into URL
resolution + redirect policy; random raw HTTP responses over a local
TCP socket into `HyperClient` — release mode, 2,000 iterations,
0 panics), and a networking section in `veyra bench` (local server
only: cold/cached/3-redirect/1 MiB fetches).

### 3.18 `veyra-js` (Milestone 7)

One `BoaRuntime` per loaded document, owned by `Engine`, built on
`boa_engine` 0.22.0 (see `docs/JS_EVALUATION.md` for the spike and
the embedding-API inventory). The crate has three modules:

- `runtime.rs` — `BoaRuntime` + the `JsRuntime` trait (`eval`,
  `drain_jobs`, `console_logs`, `clear_console`), `HostState`
  (`Rc<RefCell<…>>` with plain Rust data only — never a GC-managed
  value), timers (`setTimeout`/`setInterval`, driven by the caller
  through `tick(now: Instant)`, no threads, no sleeping), console
  capture into an owned buffer, and the GC-safety discipline:
  callbacks, listeners and wrappers live as properties of a
  `__veyra_refs` object rooted at the JS global, keyed by numeric
  ref ids; Rust keeps only the ids. Native closures capture only
  `Rc<RefCell<HostState>>` via `unsafe NativeFunction::from_closure`
  (sound because the captures contain no GC-managed values).
- `bindings.rs` — the DOM projection: `window` (= the global
  object), `document`, `console`, read-only `location.href`,
  `setTimeout`/`setInterval`/`clearTimeout`/`clearInterval`,
  `queueMicrotask` (provided natively — absent from Boa 0.22's
  default `Context`). DOM wrappers are `NativeObject`s (`NodeData`
  holding the `NodeRef`, one shared prototype per kind, identity
  preserved through a node-pointer → ref-id cache). Bindings:
  `documentElement`/`head`/`body`/`title` (get/set),
  `getElementById`/`getElementsByTagName`/`getElementsByClassName`,
  `querySelector`/`querySelectorAll` (full `veyra-style` matcher),
  `createElement`/`createTextNode`/`createComment`, `nodeType`/
  `nodeName`/`parentNode`/`parentElement`/`childNodes`/`children`,
  `tagName`/`id`/`className`/`textContent`/`innerHTML` (get/set),
  `get/set/remove/hasAttribute`, `appendChild`/`removeChild`/
  `insertBefore`/`replaceChild`, `addEventListener`/
  `removeEventListener` (listener identity = object identity via
  `JsObject::equals`), `click()`, and the `Event` object (`type`,
  `target`, `currentTarget`, `bubbles`, `cancelable`,
  `defaultPrevented`, `preventDefault()`, `stopPropagation()`).
  No unimplemented Web API is exposed: no `alert`,
  `XMLHttpRequest`, `WebSocket`, `localStorage`, `navigator`,
  `history` — pages calling them get a `ReferenceError`.
  (`fetch` and `URL` were added in M8, §3.21.)
- `events.rs` — the unified dispatch walk (capture → target →
  bubble): JS listeners from `HostState` first, then Rust listeners
  from `veyra-dom`, per node/phase; `once` listeners removed after
  firing; a throwing listener is recorded as a script error and
  dispatch continues.
- `executor.rs` — `collect_scripts` (inline classic scripts and
  inline/external module entries, in run order: classic plain →
  modules in document order → classic defer → classic async;
  module `async`/`defer` attributes collapse to document order
  among modules), `count_skipped_scripts` (`{modules, types,
  external}` — `modules` is 0 now that modules are entries),
  and `run_scripts` (throwing script recorded, later scripts
  continue; per-script size cap 1 MiB default, skipped +
  recorded, never truncated; microtask jobs drained after each
  script; a failed module never stops later scripts).
  `ScriptEntry` carries `kind: ScriptKind { Classic, Module }`
  and `url`; `ScriptRunOutcome` carries `modules_loaded` /
  `modules_failed` (see §3.22).

The `js` cargo feature (default ON in `veyra-js`,
`veyra-engine-api` and `veyra-cli`) gates Boa: without it the
crate is a stub with the same API — `eval` errors, `tick` /
`drain_jobs` return 0, dispatch falls back to Rust-only
`veyra_dom::dispatch_event` — and scripts are inert.

### 3.19 `veyra-engine-api` (Milestone 7 additions)

`Engine` owns `js_runtime: Option<BoaRuntime>`,
`scripts_enabled: bool` (default `true`),
`max_script_bytes: usize` (default 1 MiB),
`scripts_run: bool` (run-once guard) and
`js_setup_errors: Vec<JsError>`. `load_html` / `navigate` create
the runtime (`setup_js`, private) and run inline scripts
automatically (`run_scripts`, idempotent per document load);
`navigate_network` goes through `load_html`, so network pages run
scripts too. `Engine::note_dom_mutation()` is the single
invalidation point for DOM mutation: bindings set
`HostState.mutated`, `Engine` polls it after every JS entry point
(`after_js`) and calls `note_dom_mutation()`, which marks styles
dirty and chains into layout → paint → compositor — the next
`composite_now()` re-renders the mutation to pixels. Also:
`tick_js(now)` (timers + microtasks), `dispatch_event(node, type)`
and `dispatch_click(node)` (bubbles, cancelable), `script_errors()`,
`console_logs()`, `set_scripts_enabled` / `scripts_enabled`,
`set_max_script_bytes` / `max_script_bytes`, and `set_http_client`
(added for the counting-client test; in M7 it proved `<script src>`
was never fetched — in M8 it proves the fetch is attempted once and
the failure is recorded, see `docs/RESOURCE_EVALUATION.md` §4).
Without the `js` feature, or when disabled, the DOM is exactly as
parsed (tested byte-identical).

### 3.20 `veyra-cli` (Milestone 7 additions)

`veyra js <file.html> [--dump-dom] [--no-scripts]` (loads the
page, runs its inline scripts, prints console output in order +
script errors, then the final DOM with `--dump-dom`; exit 0 even
when scripts throw, exit 1 only on load failure),
`veyra js-eval "<expr>"` (empty no-DOM runtime, prints the `JsValue`
debug format; exit 1 when the expression throws),
`veyra js-fuzz [--iterations N] [--seed S]` (random JS expressions
into `eval` + random DOM-operation scripts on a harness document —
release mode, 2,000 iterations, 0 panics), and a JS section in
`veyra bench` (Context creation, trivial eval, 1e6-iteration loop,
10-script document load, 100-`appendChild` + re-render).

### 3.21 `veyra-resource` (Milestone 8)

New crate. `loader.rs` — `ResourceLoader` (holds
`Rc<RefCell<Box<dyn HttpClient>>>` shared with `Engine` and the
`fetch()` hook, so client, cookie jar and cache are the same
objects everywhere), `collect_resources` (DOM walk:
`<link rel=stylesheet>`, classic `<script src>`, `<img src>`),
`collect_background_images` (computed-style walk, after the first
style pass), `same_origin`, caps (64 resources / 5 MiB per
resource / 32 MiB total per document), `ResourceStats`,
`ResourceError { url, kind, reason }`, `fetch_api` (raw fetch for
the JS `fetch()` binding: any status returned, no content-type
gate, byte caps enforced). `image.rs` — `decode_image` (decoder
chosen by content-type, never magic bytes; pixel cap 16,777,216;
GIF first frame only) via the `image` 0.25 crate (PNG/JPEG/GIF/
WebP), `decode_data_image` / `parse_data_image` for
`data:image/*;base64,...`, and the hand-written strict base64
decoder (public as `decode_base64`). `cache.rs` — `ImageCache`
(per-`Engine`, `Rc<DecodedImage>`). Feature `resources` (default
ON); without it the crate is types + stubs (`decode_image` always
`Err`, loader inert) and the engine loads inline content only,
exactly as in M7.

### 3.22 `veyra-layout` / `veyra-paint` / `veyra-js` / `veyra-engine-api` (Milestone 8 additions)

- **Layout:** `LayoutNode.intrinsic_size: Option<(u32, u32)>`;
  `build_layout_tree_with_intrinsic` / `layout_document_with_intrinsic`
  / `LayoutEngine::set_intrinsic_sizes` (map keyed by DOM-node
  pointer, never by URL). Sizing order CSS > attributes >
  intrinsic > fallback (0); height follows the aspect ratio when
  width is CSS-constrained.
- **Paint:** `DisplayItem::Image { rect, image: Rc<DecodedImage>,
  repeat }`; `<img>` scales to its layout box (`repeat: false`),
  `background-image` tiles at natural size (`repeat: true`);
  missing image keeps the M4 placeholder. `PaintEngine::set_images`
  / `set_base_url`. The rasterizer rebuilds the pixmap from decoded
  RGBA on every rasterization (no pixmap cache yet).
- **Style:** `AuthorSheet` (`Inline` / `External`) +
  `collect_author_stylesheets_ordered` — an external sheet takes
  its document position; `Engine::computed_styles` substitutes
  the fetched + parsed sheet (skipping non-matching `media`).
- **JS:** `fetch(input, init?)` (same-origin only, GET only, any
  status is a `Response`) + minimal `URL` object, behind
  `FetchHook` installed by `Engine::setup_js` and backed by
  `ResourceLoader::fetch_api`. `executor.rs` gains
  `collect_scripts_with_sources` (external sources keyed by
  resolved absolute URL; missing source → `skipped_external`).
- **Engine:** `Engine::load_subresources` (private, synchronous,
  in order: stylesheets → script sources → first style pass →
  images → sizes into layout → pixels into paint), plus
  `loaded_resources()` / `resource_errors()` / `resource_stats()` /
  `set_max_resources()` / `set_max_resource_bytes()` /
  `clear_data()` (client cache + cookies, image cache, per-document
  records). `http_client` is now `Rc<RefCell<Box<dyn HttpClient>>>`
  so the loader and the `fetch()` hook see `set_http_client`
  replacements. `Engine::new` defaults: features `skia`,
  `network`, `js`, `resources` all ON.
- **Net:** `HttpClient` gains `fetch_raw`, `fetch_with_headers` /
  `fetch_raw_with_headers`, `clear_data` (see
  `docs/RESOURCE_EVALUATION.md` §2).
- **CLI:** `veyra resources <file.html|url>`, resource summary in
  `veyra js`, `veyra resource-fuzz` / `veyra image-fuzz`, resource
  section in `veyra bench` (see `docs/RESOURCE_EVALUATION.md`
  §5–§7).

### 3.23 ES modules (Milestone 10)

- **Loader:** `crates/veyra-js/src/loader.rs` —
  `VeyraModuleLoader` implements Boa 0.22's `ModuleLoader`
  (one required method, `load_imported_module`, returning a
  ready future; the fetch is synchronous through the hook).
  URL-based, never path-based: Boa's filesystem loader is not
  used. Specifiers resolve via `VeyraUrl::resolve` against the
  *importing module's* URL (entry: document URL); relative +
  absolute http(s) OK; bare specifiers fail ("no import maps");
  non-http(s) schemes fail; cross-origin imports fail closed
  (same-origin = scheme + host + effective port, checked before
  the hook is called). Per-URL parsed-module cache — dedupe is
  load-bearing for cycles (without it Boa's graph DFS never
  terminates on a cycle). `init_import_meta` sets
  `import.meta.url`; `import.meta.resolve` is absent (Boa 0.22
  does not provide it).
- **Runtime:** `BoaRuntime` is built with
  `Context::builder().module_loader(loader).build()`;
  `eval_module` (fresh parse, inline entries + `js-eval
  --module`), `eval_module_cached` (external entries, dedupe),
  `eval_module_exports` (namespace listing for `js-eval
  --module`), `parse_link_module` (parse + load + link, no
  evaluate — Test262 `$DONOTEVALUATE`/negative tests).
  **Entry-identity rule:** `eval_module` /
  `eval_module_exports` register the entry in the loader cache
  under its URL before loading, unless the entry is inline
  (`url == document_url` — two inline modules share the
  document URL but are distinct modules). Without it a
  self-import becomes a second module identity that evaluates
  first (found by Test262, `eval-self-once` /
  `instn-named-bndng-*`).
- **Executor:** module entries join the queue as deferred
  entries (classic non-defer → modules in document order →
  classic defer → classic async). `ScriptEntry.kind:
  ScriptKind { Classic, Module }`; `ScriptRunOutcome`
  gains `modules_loaded` / `modules_failed` (failed modules
  never stop later scripts; `modules_loaded` counts only
  modules loaded by successful entries — see
  `docs/MODULE_EVALUATION.md` §3.1).
- **Engine:** `setup_js` installs the module fetch hook (cfg
  `resources`) backed by `ResourceLoader::fetch` with
  `ResourceKind::Script` — the same MIME gate and caps as
  classic scripts, no second fetcher. Fetched module sources
  land in `loaded_resources()` (via the `module_resources`
  sink, drained after `run_scripts`); loader errors added
  during the run are synced into `resource_errors()` via the
  `resource_errors_synced` watermark. `set_scripts_enabled(false)`
  disables classic AND module scripts.
- **Resource collection:** `collect_resources` treats
  `type="module"` `<script src>` as a `ResourceKind::Script`
  request (same caps/MIME as classic).
- **CLI:** `veyra js-eval --module` (namespace exports
  printed per name); `veyra js` runs module scripts; `veyra
  js-fuzz` part (c) fuzzes module sources with a canned hook.
- **Tests:** Test262 `test/language/module-code/` subset,
  vendored at `tests/test262/` (755 files + harness +
  LICENSE), run by `crates/veyra-js/tests/test262_modules.rs`
  — 581/582 = 99.8%, floor 0.99. The single failure is a Boa
  0.22 bug (`export default` anonymous class with a static
  `name` method). Full numbers in
  `docs/MODULE_EVALUATION.md`.

### 3.24 `veyra-devtools` (Milestone 21)

New crate: a CDP-compatible automation server
("Veyra DevTools"). Transport: `tokio-tungstenite`
0.28.0 + a hand-rolled HTTP/1.1 responder on tokio for
`GET /json/version` and `GET /json/list` (two endpoints
only — no `hyper` server, no `reqwest`); the WebSocket
handshake is done by tungstenite, never by hand-rolled
header math. One `TcpListener` on `127.0.0.1` serves
both; the request head decides HTTP vs WS upgrade.
Binds loopback only, opt-in only.

- `src/protocol.rs` — hand-written `serde` protocol
  types (`CdpRequest`/`CdpResponse`/`CdpEvent`,
  `TargetInfo`, `ListEntry`, `VersionInfo`,
  `js_value_to_remote_object`,
  `js_error_to_exception_details`). No V8/WebKit keys
  anywhere — Veyra has neither.
- `src/actor.rs` — `EngineActor`: the engine thread +
  mpsc + oneshot. The engine is `!Send`, so it lives
  on ONE dedicated OS thread and never moves; commands
  execute serially. Starts with one blank page
  (`about:blank`, tab 1).
- `src/server.rs` — accept loop (current-thread tokio
  runtime), `handle_stream` (head read → HTTP or WS
  upgrade), `run_connection` (dispatch + broadcast
  events + shutdown), session routing (`sessionId` /
  flat mode), event texts.
- Shutdown: `watch::Sender::send_replace(true)` — plain
  `send` DROPS the value when no receiver exists yet,
  and the server thread subscribes asynchronously, so
  a fast `shutdown()` after `start()` would lose the
  signal (found by the parallel test run hanging;
  regression test `immediate_shutdown_after_start_never_hangs`).
- CLI: `veyra devtools [--port 9222]` — prints the
  loopback address + ws/version/list URLs, blocks until
  Ctrl-C or `Browser.close`.
- Domains: Browser, Target, Page, Runtime (partial —
  see `docs/DEVTOOLS_EVALUATION.md` §3 for the coverage
  table). Everything else → `-32601 Method not found`.
- Tests: 5 unit + 12 integration (`tests/integration.rs`,
  incl. the Playwright Node flow and a raw-CDP
  screenshot-content test). No `unsafe` in the crate.

### 3.25 `veyra-js` / `veyra-engine-api` / `veyra-css` (Milestone 21 additions)

- `Engine::evaluate_js` / `evaluate_js_awaited` (new;
  `run_scripts` behaviour unchanged), `Engine::
  call_function_on` (+ `CallArgument` in veyra-js:
  `Value` / `ObjectId` / `Json`), `Engine::
  add_init_script` / `remove_init_script` (init scripts
  run first; empty by default, M7/M10 hashes unchanged),
  `Engine::viewport()`.
- `Engine::set_color_scheme` / `set_reduced_motion` +
  `ColorScheme` / `ReducedMotion` in veyra-css
  (`media.rs`): the media evaluator now answers
  `prefers-color-scheme` and `prefers-reduced-motion`
  for real (driven by Playwright's `Emulation.
  setEmulatedMedia`).
- `encode_base64` promoted to public in veyra-resource
  (hand-rolled per workspace convention, no new dep).

### 3.26 `veyra-bidi` (Milestone 22)

New crate: a WebDriver BiDi server ("Veyra DevTools",
second protocol — CDP from M21 stays FROZEN). Same
`EngineActor` as the CDP server (no new engine thread),
same `tokio-tungstenite` 0.28.0 transport, no HTTP
endpoints (BiDi is WS-only). One WS connection = one
session (`session-{n}`); binds `127.0.0.1:9223` by
default, loopback only, opt-in only.

- `src/protocol.rs` — hand-written `serde` BiDi types
  (request / success / error / event envelopes — NOT
  CDP shapes; error codes are BiDi strings like
  `unknown method`, `invalid session id`).
- `src/session.rs` — `SessionStore` + subscriptions
  (exact or module-prefix match: `"log"` matches
  `"log.entryAdded"`).
- `src/dispatch.rs` — 19 methods (session 5, browser 2,
  browsingContext 7, script 5) + `target_event_to_bidi_events`
  (broadcast → BiDi events). Integral floats serialize
  as JSON integers (`2`, not `2.0`); objects carry a real
  Boa handle; `addPreloadScript` is REAL (via
  `Engine::add_init_script`).
- `src/server.rs` — accept loop (current-thread tokio
  runtime), `run_connection` (dispatch + broadcast drain
  + shutdown watch). Ordering rule (proven by Puppeteer):
  announcement events (`contextCreated`/`realmCreated`)
  go out BEFORE the `create` response; completion events
  (`navigationStarted`/`domContentLoaded`/`load`) go out
  AFTER the `navigate` response. Shutdown closes
  connections immediately (same `send_replace` +
  loop-top-check pattern as M21 — the first Fase 3
  version lacked the watch and hung the test suite).
- Event params are the spec's FLAT shapes (`ContextCreated.
  params` IS `BrowsingContextInfo`, not `{"context":
  Info}` — the nested form broke Puppeteer's `newPage()`).
  Two honest deviations: `contextDestroyed` stays
  `{"context": id}` (the full `Info` is gone with the tab;
  enriching it would change the FROZEN CDP actor's event)
  and `clientWindow` is absent (Veyra has no window
  concept; inventing an id would be a lie).
- CLI: `veyra bidi [--port 9223]` — prints the
  loopback address + `webSocketDebuggerUrl`, blocks until
  Ctrl-C or `browser.close`.
- Tests: 13 unit + 15 integration (`tests/integration.rs`,
  incl. the real puppeteer-core 25.19.0 flow, a hand-written
  raw-WS BiDi client, and a raw-BiDi screenshot-content
  test with pixel assertions). Playwright CANNOT attach
  to an arbitrary BiDi endpoint in 1.65.0 (proven in
  Fase 0) — the raw-WS client is the second gate, never
  presented as a Playwright test. No `unsafe` in the crate.

### 3.27 `MutationObserver` + BiDi object serialization (Milestone 23)

New module `crates/veyra-js/src/observer.rs` (Boa-free):
record + registry + merging/filtering. Observer state lives
in `HostState` (`observers: BTreeMap<u64, ObserverState>` —
ascending-id delivery order; `next_observer_id` from 1);
callbacks stored as ref ids in `__veyra_refs` (never a
`JsValue` in `HostState`). Recording happens ONLY at the
binding mutation points (`appendChild`/`insertBefore`/
`removeChild`/`replaceChild`, `textContent`/`innerHTML`
setters, `setAttribute`/`removeAttribute`, `document.title`
setter, new text-node-only `CharacterData.data` setter) —
`veyra-dom` untouched, parser untouched, no CDP/BiDi
protocol changes. Delivery via a `GenericJob` enqueued
from `record_dom_mutation` (Boa 0.22 has NO
`From<NativeJob> for Job` — verified from Boa source);
the job takes the records + clears transients + clears the
scheduling flag BEFORE invoking the callback, and never
returns `Err` (a job error clears Boa's whole queue).
`MutationRecord`s are plain objects; `addedNodes`/
`removedNodes` are JS Arrays via `wrap_node_list`.

BiDi object serialization (same milestone, BiDi layer
only — CDP untouched): `BoaRuntime::serialize_object(id,
max_depth)` walks JSON-shaped values only (undefined /
non-finite → `null`; plain objects only — prototype must
be the realm's `Object.prototype` or null; DOM nodes,
functions, Dates, RegExps, Maps, Sets, Errors fail the
walk instead of serializing as `{}`); effective depth
`min(requested, 512)`, node budget 100,000 (cycles and
hostile sparse arrays terminate in a handle-only
fallback). `Engine::serialize_object` + a new
`EngineCommand::SerializeObject` carry it through the
actor; `dispatch.rs` parses real `maxObjectDepth`
(`Some(0)` = handle-only, e.g. Puppeteer's
`evaluateHandle`; absent = unbounded default). The M22
claim "no object introspection" is superseded for BiDi;
primitives are byte-identical.

Tests: 29 Rust tests (`mutation_observer.rs`) + 11
(`object_serialization.rs`); Puppeteer BiDi Gate 1
(`puppeteer-test-mo.mjs`) returns 4 records with asserted
shapes. Playwright `page.screenshot()` still fails — the
next named gap is `window.addEventListener` (undefined on
window), then `Page.getLayoutMetrics`.

### 3.28 window EventTarget (Milestone 24)

`window` is the global object itself (`install_globals` sets
`Event`/`CustomEvent` constructors + `addEventListener`/
`removeEventListener`/`dispatchEvent` as own methods on it),
not a node — so `veyra-dom` is untouched. Window listeners
live in a separate map, `HostState.window_listeners:
HashMap<String, Vec<ListenerEntry>>` (key = event type only;
the window is a single target), with the same dedupe rule as
node listeners (same callback + type + capture = one
registration) and the same ref-id discipline (callbacks in
`__veyra_refs` as `__cb_<ref_id>`, Rust stores only ids).

`EventState` gained `target_is_window` /
`current_target_is_window` booleans (the design point:
`Option<NodeRef>` cannot represent the window); the
`target`/`currentTarget` accessors return the global object
when the matching flag is set. `composed` is stored but
unobserved (no shadow DOM); `dispatching` guards re-dispatch
(InvalidStateError). `dispatch_js_event` runs the window
capture phase FIRST (before the root's capture listeners)
and the window bubble phase LAST (after the root's bubble
listeners, only when the event bubbles); `run_window_phase`
uses `this` = the global object and `currentTarget` = the
window during the phase. `dispatch_event_at_window` is the
target phase only (all window listeners, capture + bubble in
registration order) and returns `!cancelable ||
!defaultPrevented`.

Constructors: `Event`/`CustomEvent` are built with
`FunctionObjectBuilder` (`.constructor(true)`, length 1 —
`detail` lives in the init dict, not as an argument).
`CustomEvent.prototype` chains to `Event.prototype`, which
chains to `Object.prototype`;
`detail` is read from the event's own non-enumerable
`__detail` own property (set at construction from the init
dict, default `null`) — no new `__veyra_refs` entry, so no
GC-lifetime question at all. Both constructors REQUIRE
`new`: the check is `this` = a function object, because Boa
0.22 calls a native constructor with `this` = `new_target`
(the constructor function itself), NOT the new instance —
the prototype-chain idea is wrong for Boa (found by a smoke
test, fixed by reading `boa_engine 0.22
src/native_function/mod.rs:385`). `Event` requires a type
argument (TypeError otherwise); a non-Event argument to
`dispatchEvent` is a TypeError; `passive` is parsed and
stored but NOT enforced (recorded deviation).

Tests: 20 Rust tests (`window_events.rs`); Puppeteer BiDi
Gate 2 (`puppeteer-test-window-events.mjs`) exit 0. Gate 1
(Playwright `page.screenshot()`) is still RED, now at the
next named gap: `Page.getLayoutMetrics` — see
`docs/WINDOW_EVENTS_EVALUATION.md`.

### 3.29 `Page.getLayoutMetrics` (Milestone 25)

A read-only CDP method, three layers, one definition of
content size. `Engine::layout_metrics()` (veyra-engine-api,
next to `viewport()` / `paint()`) returns `LayoutMetrics {
viewport, content_size }` and lays out first when dirty
(the `paint()` pattern — never a stale tree). `content_size`
is the root layout node's `overflow_size`
(`compute_overflow`: union of border box + descendants +
fragments), or the viewport when no layout tree exists yet.
`EngineCommand::LayoutMetrics` +
`EngineActor::layout_metrics` (M21 pattern, same
switch-to-target-then-error as `Screenshot`) carry it to the
server, whose `"Page.getLayoutMetrics"` arm returns all six
fields as plain `f64` numbers.

`deviceScaleFactor` is always 1 (the Emulation handler errors
otherwise), so device pixels == CSS pixels and the deprecated
and css* variants are numerically identical — one value, not
two hardcoded sets. No scrolling / pinch zoom exists, so all
offsets are 0 and `scale` / `zoom` are 1 (honest, not
guessed). `veyra-dom` / `veyra-layout` / `veyra-css` untouched;
`Page.captureScreenshot` untouched (`clip` still errors —
M26). Measured: fixture 800×600 → contentSize {0,0,800,600};
@1280×720 → {0,0,1280,600}; 2000px-wide div → {0,0,2000,100};
empty document → {0,0,800,0} (real root `overflow_size`).

Tests: 6 Rust tests (`tests/integration.rs`); raw-WS smoke
`cdp-layout-metrics.mjs` exit 0. Gate 1 (Playwright
`page.screenshot()`) is still RED, now at the next named gap:
`clip` in `Page.captureScreenshot` — see
`docs/LAYOUT_METRICS_EVALUATION.md`.

### 3.30 `clip` in `Page.captureScreenshot` (Milestone 26)

A real pixmap crop, three layers, one intersection rule.
`ClipRect { x, y, width, height }` (veyra-engine-api,
integer pixels) + `Engine::composite_png_clipped(width,
height, clip) -> Result<Option<Vec<u8>>, String>`: the clip
is intersected with the viewport BEFORE rasterizing (a
fully-outside clip errors without wasting a frame), then the
intersection is row-copied out of the composited pixmap into
a new `Pixmap` and `encode_png`d — no decode/re-encode, no
ignored clip. `EngineCommand::Screenshot` carries `clip:
Option<ClipRect>` (`None` = whole viewport, the M21 path);
`parse_clip` in server.rs parses + validates before
rendering (enclosing integer rect: floor origin, ceil far
edge; negative origins clamp to 0; `scale` must be 1 or
absent). The `Pixmap` cropped is Veyra's own RGBA struct
(veyra-paint), so the crop is plain byte copies — no
tiny-skia API involved. `veyra-dom` / `veyra-layout` /
`veyra-css` / `veyra-paint` untouched; BiDi untouched except
the mechanical `actor.screenshot(target_id, None)` call
site. Measured: full-viewport clip 800×600 with exact
pixels; red/blue 100×100 sub-rects with ALL pixels asserted;
partial-outside {700,0,200,600} → 100×600; negative-origin
→ 50×100; fractional {0.5,0.5,99.2,99.2} → 100×100.

Tests: 11 Rust tests (`tests/integration.rs`); raw-WS smoke
`cdp-screenshot-clip.mjs` exit 0 (IHDR 100×100). **Gate 1
(Playwright `page.screenshot()`) is GREEN for the first
time** — `{"ok":true,"screenshotBytes":13754,"title":"Veyra
MO Fixture"}`, exit 0. The blocker chain M23 → M24 → M25 →
M26 is closed — see `docs/SCREENSHOT_CLIP_EVALUATION.md`.

### 3.31 CDP DOM domain (Milestone 27)

A registry owned by the Engine, geometry read from the
layout tree. `DomRegistry` (veyra-engine-api/src/dom.rs,
new): `HashMap` pointer→id + id→`NodeRef`, monotonic
counter from 1, `clear()` on every `navigate` / new
document; `nodeId == backendNodeId` by design (one
counter — Chrome separates them; no Playwright behaviour
depends on them differing). `Engine::dom_*` methods follow
the M25 `layout_metrics()` pattern (lay out first when
dirty, then read): `dom_get_document(depth)`,
`dom_request_node(object_id)` (nodeId + ancestor
`setChildNodes` payloads), `dom_describe_node`,
`dom_resolve_node` (→ `JsObjectId` via
`BoaRuntime::object_id_for_node`, which wraps the node and
stores the wrapper under BOTH `__node_{id}` and
`__obj_{id}` — `wrap_node` alone only stores the first,
`resolve_object` only looks up the second),
`dom_get_content_quads`, `dom_get_box_model`,
`dom_scroll_into_view` (honest no-op). `DOM.Node` is
serialized in exactly one place (`node_json` in dom.rs).
Geometry: `LayoutTree::find_by_node` for the own box
(`find_own_box` returns `(BoxModel, Display)` — the
display decides the branch), `LayoutNode.lines[].fragments[]`
for pure-inline elements (one quad per fragment — the own
box of a pure inline is the union of its fragments);
atomic inlines (`inline-block`/`inline-flex`/`inline-grid`)
use the own box like blocks. The detached check (walk the
`parent` Weak chain to the document root) runs before the
layout lookup. Error strings exactly `"Node does not have
a layout object"` / `"Node is detached from document"`.

Two baseline prerequisites, fixed inside M27: the engine
thread now runs with a 64 MiB stack (`thread::Builder` in
`EngineActor::start`) — Playwright's ~15-level nested
`callFunctionOn` arguments overflowed the 2 MiB default
(Boa 0.22 costs ~400–470 KB native stack per level); and
three Runtime prerequisites — `subtype: "node"` on node
RemoteObjects (`Engine::object_is_node`, one extra
in-process round-trip per object result in the
`Runtime.evaluate`/`callFunctionOn` arms),
`Runtime.getProperties` (`BoaRuntime::object_properties`
via `own_property_keys`; at M27 no enumerability — Boa 0.22 has
no descriptor query; M31 fixed this via `Object.keys` — see
§40), `Runtime.releaseObject`
(`delete_from_refs`, already existed). All new `veyra-js`
methods have stub versions (inherent methods only, no
trait methods — the M23 recursion lesson). `veyra-dom` /
`veyra-layout` / `veyra-css` untouched; BiDi untouched
(`locateNodes` is M28).

Tests: 15 Rust tests (`tests/integration.rs` — fixture
geometry hand-computed: content (35,35,200,100), border
(20,20,230,130); inline span = 60 fragment quads; a
depth-100 nested-literal regression test); raw-WS smoke
`cdp-dom.mjs` exit 0. Gate 1 (Playwright DOM) is RED at
the next named gap — node `dispatchEvent` (M24 did
`window.dispatchEvent` only). Documented deviations:
margin quad uses the post-collapse stored margin; inline
box model is a first-fragment approximation. See
`docs/DOM_EVALUATION.md`.

### 3.32 `Node.prototype.dispatchEvent` (Milestone 28)

One propagation walk, two entry points
(`crates/veyra-js/src/events.rs`). `run_propagation_walk`
— window capture → node capture (root → parent) → target
(capture+bubble, registration order) → bubble (parent →
root, only when `bubbles`) → window bubble last (only when
`bubbles`) — is shared by `dispatch_js_event` (M7, fresh
event built inside) and the new `dispatch_event_at_node`
(M28, already-constructed event + target node); there is
no second copy of the loop. `finish` is the single place
that clears `dispatching` — every exit of the walk and of
`dispatch_event_at_window` goes through it, so the same
event can be dispatched again afterwards (the explicit
clear line in `dispatch_event_at_window` was removed as
redundant). The binding (`build_node_proto`,
`bindings.rs`) mirrors the M24 window binding: `this`
must be a node wrapper, arg 0 must be an Event object
(`this_event_state`), `dispatching` → TypeError
`"InvalidStateError: Event is already being dispatched"`,
return `!(cancelable && default_prevented)`. Document
inherits it through the document proto's chain to the
node proto — verified by test, not assumed. `veyra-dom` /
`veyra-layout` / `veyra-css` / `veyra-devtools` /
`veyra-bidi` untouched; no protocol change.

Tests: 12 Rust tests (`crates/veyra-js/tests/
node_dispatch.rs` — exact bubble order, no-bubble,
cancelable/non-cancelable returns, document dispatch,
stopPropagation, re-dispatch InvalidStateError, reuse
after finish, non-Event TypeError, once + throwing
listener + `detail`); raw-WS smoke `cdp-node-dispatch.mjs`
exit 0. Gate 1 (Playwright DOM) moved exactly one named
gap forward: `_markAsTargetElement` now passes, and the
failure is `ReferenceError: Node is not defined`
(`previewNode` uses `Node.TEXT_NODE` /
`Node.ELEMENT_NODE`; the global `Node` constructor does
not exist yet — candidate M29). See
`docs/NODE_DISPATCH_EVALUATION.md`.

### 3.33 Global `Node` constructor + traversal accessors (Milestone 29)

`build_node_constructor` (`crates/veyra-js/src/bindings.rs:2721`)
follows the M24 `build_event_constructor` pattern but
deliberately does NOT use `this_is_constructed`: the native
closure always throws `TypeError("Illegal constructor")`,
whether called with `new` or without — `Node` is an
abstract interface. `FunctionObjectBuilder`
`.name("Node").length(0).constructor(true)`; `ctor.prototype`
is the SAME `node_proto` object (not a copy) and
`node_proto.constructor = ctor`, so `instanceof Node` works
for elements, documents, text, and comments with no chain
changes; 12 static constants `ELEMENT_NODE=1` …
`NOTATION_NODE=12`. The constructor is built in
`install_globals` BEFORE `node_proto` is moved into
`__veyra_refs`, and installed on the global next to `Event`.

New accessors in `build_node_proto`: `nodeValue`
(Text/Comment → data, else `null`; setter =
`set_character_data`, silent no-op for other kinds),
`firstChild` / `lastChild` (named-borrow fix for the E0597
temporary-borrow error), `nextSibling` /
`previousSibling` (via `veyra_dom`'s `next_sibling` /
`previous_sibling`), `ownerDocument` (Document → `null`,
else `HostState.document_root` wrapped). New `attributes`
accessor in `build_element_proto`: snapshot NamedNodeMap
minimal (`length`, indexed `[i]` → `{name, value}`,
`getNamedItem`); elements without attributes → `length 0`;
non-elements never reach the element proto → `undefined`.
`set_character_data` is a new shared helper (in-place set
for Text|Comment + one merged `characterData` record);
the M23 `data` setter was refactored onto it with
behavior unchanged. `veyra-dom` / `veyra-layout` /
`veyra-css` / `veyra-devtools` / `veyra-bidi` untouched;
no protocol change.

Plan correction (§2.1.3): the plan's literal assertion
`Object.getPrototypeOf(createElement('div')) ===
Node.prototype` is false by construction — an element
wrapper's direct prototype is `element_proto`, which
chains to `node_proto`. The identity claim is proven
instead via a text node's direct proto, an element's
double-hop proto, `isPrototypeOf`, and `constructor`.

Tests: 12 Rust tests (`crates/veyra-js/tests/
node_global.rs` — constants, typeof/name, corrected
prototype identity, instanceof incl. negatives,
new/call throws, nodeValue incl. setter no-op,
traversal + wrapper identity, ownerDocument,
attributes); raw-CDP Gate 2 `cdp-node-global.mjs`
exit 0. Gate 1 (Playwright DOM) moved past `Node is not
defined` — `$` now returns a handle — and now HANGS in
`textContent()`: Veyra's CDP `Runtime.callFunctionOn`
ignores `returnByValue: true` for object results
(always `{type:'object', objectId}`, no `value`), while
the Playwright driver reads `remoteObject.value` →
`undefined` → `continuePolling` forever. That is a named
CDP protocol gap (candidate M30), not a JS-engine gap.
See `docs/NODE_GLOBAL_EVALUATION.md`.

### 3.34 CDP `returnByValue` for object results (Milestone 30)

`maybe_add_return_value` (`crates/veyra-devtools/src/
server.rs`, before `handle_message`) is the single helper
both `Runtime.evaluate` and `Runtime.callFunctionOn` call
in their `Ok` branch, AFTER the `subtype: "node"`
insertion: when the client asked for `returnByValue: true`
and the result is `JsValue::Object(id)`, it calls
`actor.serialize_object(target_id, id, u32::MAX)` — the
M23 engine serializer BiDi already uses via
`EngineActor` (no new `EngineCommand`); `Some(json)` is
inserted as `"value"` (objectId + description + subtype
kept; a JSON array also gains `subtype: "array"`);
`None` (function, node, date, circular, getter-throws)
stays handle-only with no `value` — never an error, never
a fabricated value. Depth is `u32::MAX` (BiDi's default);
the runtime caps (depth 512, 100k nodes) do the bounding.
Primitives are untouched; `returnByValue: false`/absent
keeps the M21 handle-only form byte-identically (guarded
by tests). The M21 comments claiming "objects never carry
`value`" in both arms and in `protocol.rs`
(`js_value_to_remote_object`) were corrected — the
mapping function itself still builds the handle form;
only the caller adds `value`.

### 3.35 `enumerable` in `Runtime.getProperties` (Milestone 31)

`ObjectProperty` (`crates/veyra-js/src/runtime.rs`) gained
`enumerable: bool`; `BoaRuntime::enumerable_keys` is the
single source of truth: one native `Object.keys` call per
object (per prototype link when `ownProperties` is false),
through the realm's INTRINSIC `Object` constructor
(`intrinsics().constructors().object().constructor()` —
not `globalThis.Object`, which page code could shadow).
`Object.keys` needs no descriptor query — Boa 0.22 exposes
none publicly (`__get_own_property__` is `pub(crate)`) —
and never invokes getters. The server arm
(`crates/veyra-devtools/src/server.rs`) sends
`"enumerable"` per property; `writable`/`configurable`
are NOT reported (that needs `getOwnPropertyDescriptor`
per key). A throwing `Object.keys` (e.g. a Proxy
`ownKeys` trap) fails the whole call — never a silent
fallback to "everything enumerable". No signature changes
anywhere else: `Engine::object_properties`,
`EngineCommand::GetProperties`, and
`EngineActor::get_properties` only transport the struct.
Playwright DOM Gate 1: `$$` is green (`$$ count OK`);
the next stop is `waitForSelector('#late')` timing out —
the CDP server never ticks JS timers (`Engine::tick_js`
exists but nothing in `veyra-devtools` calls it), so the
fixture's `setTimeout(300)` never fires. `requestAnimationFrame`
is still `undefined` (separate gap).

Tests: 9 new `return_by_value_*` in
`crates/veyra-devtools/tests/integration.rs` (object value,
nested array + subtype array, no-value-when-false ×2,
function/node/circular no-value, Playwright-shaped
callFunctionOn object, primitive regression guard) +
`runtime_evaluate_mapping` updated (`({v: 7})` now
`value == {"v": 7.0}` — serde_json parses server numbers
as floats, so tests compare float literals). Raw-CDP Gate 2
`cdp-return-by-value.mjs` exit 0. Gate 1 (Playwright DOM)
no longer hangs: `$ + textContent OK`, then stops at the
next named gap, `page.$$('li')` → 0 items, because
`Runtime.getProperties` reports no `enumerable` (M27
deviation; Playwright's CDP `getProperties` skips every
property with `!property.enumerable`) — candidate M31.
See `docs/RETURN_BY_VALUE_EVALUATION.md`.

### 3.36 Engine thread ticks JS timers (Milestone 32)

`engine_thread_main` (`crates/veyra-devtools/src/actor.rs`)
replaced blocking `rx.recv()` with
`rx.recv_timeout(TICK_INTERVAL)` (10 ms, named constant):
on `Timeout` it calls `engine.tick_js(Instant::now())`;
on `Disconnected` it exits the loop (unchanged behavior).
No new `EngineCommand` variant, no ticker thread, no
ticking inside `evaluate`/`callFunctionOn`, no CDP-only
ticking. CDP and BiDi both get timers because both start
from the same `EngineActor`. `BoaRuntime::tick`,
`Engine::tick_js`, `set_timer`, and timer semantics are
untouched — M32 only adds a CALLER. `Engine::tick_js`'s
doc comment was corrected ("no background thread" is no
longer true under the servers; the CLI/tests still drive
time manually). Idle tick cost measured: median ~7.6 µs
(debug profile, 10,000 ticks) — ~0.08% of one core at
100 ticks/s; the 10 ms cadence was kept after explicit
re-evaluation (see `docs/TIMER_TICK_EVALUATION.md` §2.4).
Only the ACTIVE tab ticks; a long-running script still
blocks ticks (synchronous engine, no preemption).
Side effect, documented: `tick` drains microtask jobs, so
MutationObserver callbacks now fire ~1 tick after a
mutation under the servers (the M23 double-await nuance
no longer applies there). Playwright DOM Gate 1: `#late`
now appears (timer fires), but `waitForSelector` still
times out — the next named gap is `Node.isConnected`
(missing; `elementState` returns `error:notconnected`
before `computeBox`). `requestAnimationFrame` is still
`undefined`.

Tests: 4 new `timer_tick_*` in
`crates/veyra-devtools/tests/integration.rs` + raw-CDP
Gate 2 `cdp-timer-tick.mjs` (exit 0). See
`docs/TIMER_TICK_EVALUATION.md`.

### 3.37 `Node.isConnected` (Milestone 33)

Read-only accessor on the node prototype
(`build_node_proto`, `crates/veyra-js/src/bindings.rs`,
M29 pattern): a parent-chain walk via `parent_node`
(`veyra-dom`, already existing) until `Document` —
`true` iff the walk reaches a node with `kind ==
NodeKind::Document`. The document itself is connected
(0 steps); a never-appended `createElement` is not; a
detached subtree is not. No new `HostState`, no
`veyra-dom`/protocol/layout/paint/style change.
`removeChild` already existed as a public detach API, so
the append-then-detach test needed no new API.
`NodeKind` has no `DocumentFragment` variant, so the
fragment case cannot occur yet. Playwright DOM Gate 1:
`waitForSelector` and `locator textContent` now pass —
`notconnected` is gone — then `boundingBox` fails
because `DOM.getBoxModel` is called with an objectId the
driver itself already released: `DOM.resolveNode`
returns a STABLE objectId per node (wrapper cache) while
Chrome mints a fresh id per resolve, so releasing one
temporary handle kills the live handle (next named gap:
CDP objectId freshness, candidate M34). Two plan
corrections: `Frame.waitForSelector` never checks
"stable" (stability check lives on the actionability
path), and `locator.textContent()` reads
`element.textContent` directly, not via `elementText()`.

Tests: 8 new in `crates/veyra-js/tests/node_isconnected.rs`
+ raw-CDP Gate 2 `cdp-node-isconnected.mjs` (exit 0). See
`docs/NODE_IS_CONNECTED_EVALUATION.md`.

### 3.38 Fresh objectId per `DOM.resolveNode` (Milestone 34)

`object_id_for_node` (`crates/veyra-js/src/runtime.rs`)
no longer returns the wrapper cache's stable id: it
still calls `wrap_node` (one wrapper per node, identity
unchanged), then mints a FRESH id from `next_ref_id`
and stores the SAME wrapper under `__obj_{fresh}` —
the `boa_to_host` pattern (evaluate / callFunctionOn
already minted fresh since M27). Each resolve gets its
own id, so releasing one handle never kills another
handle to the same node (Chrome semantics). `release_object`
is unchanged (deletes exactly the requested `__obj_{id}` —
no no-op, no refcounting); `resolve_object` /
`node_for_object_id` / `boa_to_host` / `wrap_node` /
`wrapper_cache` untouched; `DOM.requestNode` and other
DOM methods untouched. The `dom_resolve_node` comment
(engine-api `dom.rs`) claiming resolve returns "the same
id `Runtime.evaluate` would return" was corrected — that
claim is now deliberately false. Playwright DOM Gate 1
is **GREEN, all six steps** — the first green Playwright
DOM gate in Veyra's history (`boundingBox` returns
200×100, `#hidden` returns null). The "lanjut sampai
gate hijau" chain is CLOSED at M34. Note (not a gate):
each resolve leaves one `__obj_*` entry until released —
the same model as evaluate.

Tests: 1 new `dom_resolve_node_fresh_ids` in
`crates/veyra-devtools/tests/integration.rs` (failed
before the fix, `"2" vs "2"`) + raw-CDP Gate 2
`cdp-objectid-fresh.mjs` (exit 0). See
`docs/OBJECTID_FRESH_EVALUATION.md`.

### 3.39 `requestAnimationFrame` + `performance` + `Element.getBoundingClientRect()` (Milestone 35)

Three APIs Playwright's actionability stability check
needs, all previously `undefined`. `requestAnimationFrame`
/ `cancelAnimationFrame` are globals: callbacks queue in
`HostState` (`raf_callbacks`, ids from 1 like timers)
and drain in `BoaRuntime::tick` after timers, with
snapshot semantics — a callback registering a new rAF
during a drain fires on the NEXT tick; the argument is
the `performance.now()` timestamp at call time; a
throwing callback records a script error and never stops
the others. No new ticker thread, no M32 cadence change.
`performance` is a global with `now()` (ms since a time
origin captured ONCE at `HostState` creation — never
`state.now`, which moves each tick) and `timeOrigin`
(epoch ms). `Element.getBoundingClientRect()` returns a
plain object `{x, y, width, height, top, left, right,
bottom}` (not a `DOMRect`) — the border box in CSS px,
viewport-relative; inline = union of its line fragments;
no layout box = all zeros; a bare runtime (no hook) throws
a `TypeError`, never fake zeros. The bridge follows the
`fetch_hook` precedent: a `LayoutHook` in `HostState`
(tuple rect — `veyra-js` stays free of `veyra-layout`),
installed by the Engine in `setup_js` over a geometry
map (`node pointer → border box`) refreshed only on
layout rebuilds; `evaluate_js` / `evaluate_js_awaited` /
`call_function_on` lay out first (verified no-op when
clean via `layout_count`).

One documented deviation: `await_promise_value` now pumps
`tick` while awaiting a promise — without it, a promise
waiting on a tick-driven callback can never settle inside
one evaluate, and Playwright's stability await deadlocks
by construction (each retry creates a FRESH stability
promise; the actor loop only ticks between commands).
Future timers / fetches still error "promise did not
settle" (no real-time waiting in the loop).

Playwright stability Gate 1 is RED — but NOT on M35's
APIs: the driver's `retarget()` calls
`element.matches()` (undefined) before `closest()`
(also undefined). A page-side polyfill probe proves those
two are the ONLY blockers (with them, the whole gate is
green). `playwright-dom-mo.mjs` stays GREEN as a
regression. See `docs/RAF_RECT_EVALUATION.md`.

Tests: 9 new `crates/veyra-js/tests/raf_rect.rs` + 3
rect-value tests in `crates/veyra-devtools/tests/
integration.rs` (`#target` → (20,20,230,130); `#hidden`
→ all zeros; inline span = union of its fragments) + 1
layout no-op test in `crates/veyra-engine-api/tests/
layout.rs` + raw-CDP Gate 2 `cdp-raf-rect.mjs` (exit 0).

### 3.40 `Element.matches` + `Element.closest()` (Milestone 36)

Playwright's `retarget()` (stability path) calls
`element.matches(...)` then `element.closest(...)` — both
were `undefined` in Veyra, and a page-side polyfill probe
(M35) proved they were the ONLY blocker for Gate 1
stability. M36 builds both natively on the Element
prototype, on top of the selector engine `querySelector`
already uses: `matches` is one call to
`matches_selector_str` (bindings.rs:73); `closest` walks
`parentElement` from the element itself, calling
`matches` on each ancestor, first match wins or `null`.
An invalid selector is a SyntaxError (the
`select_descendants` message format), never a silent
`false`; a non-string argument is a TypeError. No selector
engine change was needed: the engine already handles
every `retarget` selector (comma lists via `SelectorList`,
`[attr]` / `[attr=value]` with case-insensitive value
comparison, case-insensitive tags) — proven by 8 new
tests in `crates/veyra-js/tests/matches_closest.rs`
(including every `retarget` selector string verbatim)
and raw-CDP Gate 2 `cdp-matches-closest.mjs`.

Gate 1 Playwright stability (`playwright-stable.mjs`) is
GREEN for the first time: `waitForElementState('stable')`
resolves, rect 200×100, rAF timestamp numeric,
`performance.now()` increases (`{"ok":true}`, exit 0).
`playwright-dom-mo.mjs` stays GREEN as a regression. See
`docs/MATCHES_CLOSEST_EVALUATION.md`.

### 3.41 Full click — `MouseEvent` + `getComputedStyle` + hit-test + CDP `Input.dispatchMouseEvent` (Milestone 37)

Playwright's `_performPointerAction` runs
`checkElementStates(node, ["visible","enabled","stable",
"non-inert"])` → `DOM.scrollIntoViewIfNeeded` (M27, proven
by test, not rebuilt) → `_clickablePoint`
(`DOM.getContentQuads`, M27) → `setupHitTargetInterceptor`
(`expectHitTarget`: `document.elementsFromPoint` +
`document.elementFromPoint` + the
`getComputedStyle(singleElement).display === "contents"`
branch, then walk up via `parentElementOrShadowHost`) →
`Input.dispatchMouseEvent`. The interceptor's listener
ignores non-trusted events without `__pwTrustedSynthetic`
and `stop()` returns `"done"` — Veyra's untrusted
synthetic events pass WITHOUT faking `isTrusted` (verified
from `coreBundle.js`).

M37 builds the three pieces the driver reads, all
together (the M35 trap, now proven by Gate 1 step 7 —
`display:none` is detected ONLY because all three
exist): `window.getComputedStyle` (snapshot via a new
`StyleHook` in `HostState`, `Option<Rc<ComputedStyle>>`),
`document.defaultView` (read-only, the same object as
`window`), and `Element.checkVisibility` (self + ancestors
through the style hook; default = `display: none`,
`checkVisibilityCSS` adds `visibility`,
`checkOpacity` adds `opacity: 0`). Engine side:
`dom::hit_test` (DFS over the M35 geometry map — deepest
wins, ties → last in document order, zero-area excluded,
text nodes never targets) + `style_snapshot`
(`Rc<RefCell<HashMap<usize, Rc<ComputedStyle>>>>`,
populated in `computed_styles()`, cleared in `setup_js`,
same pattern as the geometry map — the plan's "install
`computed_style_for` directly as hook" is
unimplementable as written, `&mut self` cannot be an
`Rc<dyn Fn>` closure) + `Engine::dispatch_mouse_event`
(`Moved` → `mousemove`; `Pressed` → `mousedown`;
`Released` → `mouseup` + `click` + `dblclick` when
`clickCount >= 2`; empty point → Ok, no event).
`MouseEvent` chains to `Event.prototype` (`detail` is a
NUMBER); the CDP arm maps `mouseMoved`/`mousePressed`/
`mouseReleased` and errors on `mouseWheel`
(`"unsupported operation"`, no scrolling) and unknown
types.

Gate 1 `playwright-click.mjs` is GREEN, exit 0
(`locator.click()` → 1, `mouse.click()` → 2, `dblclick()`
→ 4, `inner.click()` → 5, `hover()` OK, disabled throws
"not enabled", hidden throws "not visible");
Gate 2 `cdp-input-mouse.mjs` is GREEN (`{"ok":true}`);
`playwright-dom-mo.mjs` + `playwright-stable.mjs` stay
GREEN, byte-identical. See `docs/CLICK_EVALUATION.md`.

### 3.42 Keyboard — focus model + input value model + `Input.dispatchKeyEvent`/`Input.insertText` (Milestone 38)

Playwright's `_fill` runs `checkElementStates(node,
["visible","enabled","editable","non-inert"])` →
`injected.fill(node, value)`: set-value-type inputs get
`input.value = value` + `input` + `change` directly;
text-like inputs / textareas go through `selectText`
(`input.select()` + `focus()`; textarea:
`selectionStart = 0`, `selectionEnd = value.length`,
`focus()`) → `"needsinput"` → the driver sends
`Input.insertText(value)` (or `press("Delete")` when
empty). The driver NEVER dispatches `change` itself in
the fill path — the only `dispatchEvent(new
Event("change"` in the bundle is the set-value-type
branch — so Veyra's `change`-on-blur (Chrome behavior:
fire at blur when the value moved since focus) is what
makes the plan's "input 1×, change 1×" expectation
true. `_type` / `_press` go through `_focus` →
`injected.focusNode`: `node.focus()` ×2, then — when
the input was not previously focused —
`input.setSelectionRange(0, 0)`; `_activelyFocused`
reads `node.getRootNode().activeElement` and calls
`node.ownerDocument.hasFocus()`, so BOTH had to exist
before any `type`/`press` could work (they were not in
plan §3.1). The caret after fill + type is the DRIVER's
doing, not an append: filling #bio/#age unfocuses
#name, so `focusNode` resets its caret to 0 and
`type('!')` yields `"!Elfan"`.

M38 builds: `HostState.active_element` + `input_state`
(per node pointer; `value`, `selection_start/end`,
internal `anchor`/`default_value`/`value_at_focus`),
`KeyboardEvent`/`InputEvent` (on `Event.prototype`, no
`UIEvent`), `BoaRuntime::insert_text` +
`dispatch_key_event` (full keydown → keypress →
beforeinput → insert → input sequence; Enter in a
textarea = `insertLineBreak`; Backspace/Delete;
arrows; a prevented `keydown` suppresses keypress +
edit), `Engine::dispatch_key_event`/`insert_text`
(routing only), and the CDP arms
`Input.dispatchKeyEvent` + `Input.insertText`. The two
M37 §7 small fixes land here: the UA sheet gains
exactly ONE rule (`button { display: inline-block; }`)
and `DOM.resolveNode` threads `objectId` (arm → actor
→ engine). Found and recorded, not fixed: unstyled
`<input>`/`<textarea>` lay out 0 high (no intrinsic
form-control size), so the driver's `computeBox` calls
them "not visible" — the gates use explicit sizes in
the fixture.

Gate 1 `playwright-keyboard.mjs` is GREEN, exit 0
(fill → `"Elfan"`, `type('!')` → `"!Elfan"`,
ArrowRight ×2 + Backspace → `"!Efan"`, Enter →
keydown/keyup, disabled → "not enabled", readonly →
"not editable", bare button `boundingBox()` = 200×100
at (0,0)); Gate 2 `cdp-input-keyboard.mjs` is GREEN
(`{"ok":true}`); `playwright-dom-mo.mjs` +
`playwright-stable.mjs` + `playwright-click.mjs` stay
GREEN, byte-identical. See
`docs/KEYBOARD_EVALUATION.md`.

### 3.43 Network events — engine `NetworkLog` + CDP `Network` domain (Milestone 39)

The engine records every fetch in `NetworkLog`
(`crates/veyra-engine-api/src/network.rs`): per-document
records (by requestId, for `Network.getResponseBody`,
body store cap 32 MiB) + the pending CDP event queue.
Each fetch emits `requestWillBeSent` →
`responseReceived` → `loadingFinished` (or
`loadingFailed`), one requestId per fetch — a redirect
reuses the id, the N+1-th `requestWillBeSent` carrying
the previous hop as `redirectResponse` (the hops come
from `HttpResponse.redirects: Vec<RedirectHop>` in
`veyra-net`; the loader threads real headers +
`final_url` through `LoadedResource`, and a
received-but-refused response through
`ResourceError.http_response`). `fetch()` and module
imports report through a shared hook sink
(`NetworkFetchRecord`), drained in `after_js` after
every JS entry point. The document requestId IS the
navigation's loaderId: the actor mints it BEFORE the
fetch and passes it via
`Engine::navigate_with_loader`. The actor drains
`take_network_events()` after every fetch-capable call
(navigate — before `LoadFired`, even on failure —
evaluate, `callFunctionOn`, `createTarget`, timer ticks)
and broadcasts `TargetEvent::NetworkEvents`; the server
forwards only to sessions with `Network` enabled
(`Network.enable` / `Network.disable` are real arms now;
`Network.getResponseBody` reads the engine store).
`navigate_network` uses `fetch_raw`: 4xx/5xx LOAD as
the document (Chrome behaviour); only transport
failures fail the navigation, with a real Chrome
`net::ERR_*` `errorText` (`veyra_net::net_error_text`).
`fromDiskCache` is always `false` (in-memory cache,
never disk); `data:` URLs are never emitted. There is
no `networkidle` timer in Veyra — `networkidle` is
driver-side; Veyra only owes the correct triplets. BiDi
has no network events yet (a separate milestone).

Gate 1 `playwright-network.mjs` is GREEN, exit 0
(networkidle goto, redirect to `/final`, 404 recorded
not failed, refused host → `net::ERR_CONNECTION_REFUSED`,
`waitForLoadState('networkidle')` resolves); Gate 2
`cdp-network.mjs` is GREEN (`{"ok":true}`);
`playwright-dom-mo.mjs` + `playwright-stable.mjs` +
`playwright-click.mjs` + `playwright-keyboard.mjs` stay
GREEN, byte-identical. See
`docs/NETWORK_EVALUATION.md`.

### 3.44 Touch — `Touch` / `TouchEvent` + active-touch tracking + mouse compat + minimal browser contexts (Milestone 40)

`Touch` (standalone prototype, NOT an `Event`) +
`TouchEvent` (chains to `Event.prototype`, no `UIEvent`) +
minimal `navigator` (`maxTouchPoints` only) in veyra-js;
`BoaRuntime::dispatch_touch_event` dispatches through the
one M28 walk and returns false when cancelled (the
`dispatch_mouse_event` contract). The engine tracks active
touches (`HashMap<id, ActiveTouch>`, cleared per navigation
in `setup_js`) and dispatches one `touchstart` /
`touchmove` / `touchend` / `touchcancel` per distinct hit
target, with `touches` = all active, `targetTouches` =
active on that target, `changedTouches` = the points of
this event. An empty `touchEnd` ends every active touch
(the driver shape); a `touchMove` for an unknown id is
ignored. When the last active touch lifts uncancelled
(start AND end), exactly one compatibility mouse sequence
runs (M37 path) at the first ending touch (lowest
identifier — `ending` is sorted). CDP arms
`Input.dispatchTouchEvent` (real) and flips
`Emulation.setTouchEmulationEnabled` to success (default
`maxTouchPoints` 1). **Minimal `Target.createBrowserContext`**
(+ dispose, context-tagged `createTarget`): the plan
assumed `browser.newContext({ hasTouch: true })` works —
it needs this arm, and the driver gates `touchscreen.tap`
on the context OPTIONS, so no CDP-session workaround can
substitute. Contexts share the engine: NO cookie/storage
isolation (recorded deviation; full isolation stays the
`browser.createUserContext` milestone). Gate 1
`playwright-touch.mjs` is GREEN, exit 0 (tap, locator.tap,
disabled/hidden throws, maxTouchPoints 1 on the hasTouch
page, preventDefault suppresses the click, injected
`dispatchEvent` touchstart); Gate 2 `cdp-touch.mjs` is
GREEN (`{"ok":true}`); dom-mo + stable + click + keyboard
+ network stay GREEN, byte-identical. See
`docs/TOUCH_EVALUATION.md`.

### 3.45 Runtime JS per tab (Milestone 41)

The engine holds one `BoaRuntime` per tab (`TabJs`: runtime
+ `DomRegistry` + geometry map + style snapshot + active
touches + `scripts_run` + `NetworkLog` + loader id + network
sink + `maxTouchPoints` + setup errors, in
`Engine.js_runtimes: HashMap<u64, TabJs>`), replacing the 11
former per-document fields. `setup_js_for(tab_id)` builds
the runtime in two phases (immutable browser borrow, then
replace the entry, preserving `network_log` /
`current_loader_id` / `max_touch_points` across a
re-navigation). `tick_js` ticks every live runtime without
switching the active tab. `Engine::close_tab` is the single
entry point for closing a tab (close + drop the `TabJs`);
the actor CloseTarget arm uses it. `Emulation.setTouchEmulationEnabled`
carries the session target; network events broadcast per
tab. Measured on the release server: ~625 KiB RSS per tab
(empty document + runtime), `Target.createTarget` median
2.5–6.6 ms, idle CPU 0.2–0.4% of one core with 1–4 idle
tabs, per-runtime tick single-digit microseconds (below the
measurement floor). No cookie/storage isolation — that stays
the `createUserContext` milestone. See
`docs/RUNTIME_PER_TAB_EVALUATION.md`.

### 3.46 Cookie/storage isolation per browser context (Milestone 42)

The engine owns the browser-context registry
(`browser_contexts: Vec<String>`, creation order, `ctx-N`
ids) as the single source of truth for CDP + BiDi; disposing
a context closes its tabs, forgets the id, and drops its jar
+ cache, all in the engine. Each context owns its own
`CookieJar` + HTTP cache: `HttpClient`'s 5 fetch methods
take a `context: &str` first parameter and every
`HyperClient` variant funnels into one `fetch_with_cache`
that picks the per-context jar + cache.
`ResourceRequest.context_id` carries the context through
the engine; `ImageCache` is keyed `(context, url)`;
`fetched_sheets` / `script_sources` are keyed
`(context, url)`. `CookieJar` parses `HttpOnly` now, and
offers `list` / `set` / `remove` (`CookieView` /
`CookieInput`, RFC 6265 default-path). CDP exposes
`Storage.getCookies` / `setCookies` / `clearCookies` per
`browserContextId` and `Target.createBrowserContext` /
`disposeBrowserContext` / `getBrowserContexts` through the
actor; BiDi exposes `browser.createUserContext` /
`removeUserContext` / `getUserContexts`,
`browsingContext.create {userContext}`, and
`storage.getCookies` / `setCookie` / `deleteCookies`. The
server drains pending broadcast events before the
`disposeBrowserContext` reply (same pattern as
`createTarget`): Playwright marks a page closed only once
`detachedFromTarget` has been processed. Jars/caches are
lazy per context (empty until the first fetch). Still no
`localStorage` / `sessionStorage` / IndexedDB — a
`storageState` carrying `origins` fails honestly. See
`docs/CONTEXT_ISOLATION_EVALUATION.md`.

### 3.47 Load latency: concurrent fetching + early DCL (Milestone 44)

Subresources are fetched concurrently (`fetch_many`, cap 6,
one `block_on`, no new threads): batch 1 stylesheets+scripts,
then `computed_styles()`, then batch 2 images; results applied
in document order, NetworkLog in document order. The engine
fires a `NavigationMilestone::DomContentLoaded` after parse,
before `load_subresources`; the CDP server forwards it live
(`await_with_live_events`) while the navigate command is still
running, with `frameNavigated` emitted first in the same live
event (Playwright wipes a pre-commit DCL). `LoadFired` now
emits only lifecycle `load` + `loadEventFired`. Measured on
Wikipedia: release goto 8.5 s median (was 11.06 s CLI), debug
still ~18 s — `computed_styles` is 10.84 s debug / 2.62 s
release on that page, the next bottleneck (STYLE phase, not
the closed layout arc). Decode is 0.04 s release: not a
bottleneck. See `docs/LOAD_LATENCY_EVALUATION.md`.

### 3.48 `computed_styles`: allocation-free selector matching (Milestone 45)

Phase A measured the STYLE phase on Wikipedia (9,181 elements,
951 compiled rules): matching was 56% of `computed_styles`
(1,475 s of 2,634 s), almost all of it the matcher loop
(1,462 s) — each descendant-combinator candidate built a `Vec`
of all ancestors (cloning every `Rc`) and then deep-cloned the
whole selector prefix per ancestor tested. The fix (one file,
`veyra-style/src/matching.rs`) matches on slices
(`matches_parts(node, &parts[..i])`), walks ancestors and
general siblings lazily, nearest-first, and drops the
`Vec::collect` class check and the `String` allocations in
`attr_matches`. Result: matcher loop −73%, `computed_styles`
release 2.62 s → 1.80 s median (Gate 1 ≤ 1.83 s), Playwright
goto release median 8.53 s → 6.89 s. Hashes M11 unchanged —
the fix is allocation-only, no semantic change. The customs
3-clone (0.87 s, 33%) is now the largest remaining cost and
the next target (H1). Debug goto still exceeds the 10 s
Playwright timeout. See `docs/STYLE_PROFILE_EVALUATION.md`.

### 3.49 Preload scanning (Milestone 46)

A byte-level scanner (`veyra-resource/src/scan.rs`) reads the raw
HTML for stylesheet/script/image URLs — same rules as
`collect_resources`, proven identical on 15 fixtures and on live
Wikipedia HTML (50/50) — and a forked HTTP client
(`HttpClient::fork`, shape a2: shared `Arc<ClientState>` for
cookies/cache, fresh runtime + transport because the hyper-util
pool is runtime-bound) fetches them on a `"veyra-preload"`
thread while the engine parses. The join is LATE: batch 1 runs
without waiting (a sheet still in flight is fetched twice,
bounded and documented), the thread is joined after
`computed_styles` and before batch 2, so the ~2 s style pass
hides the preload's cold-pool fetch. Measured: fixture fetch
67–68 ms vs DCL 763 ms (overlap ~695 ms); Wikipedia goto
release A/B, same session, ON 4.95 s vs OFF 5.37 s median
(win ~0.42 s). Battery 866/886/866, hashes M11 unchanged,
fuzz 2000/2000, 8 Gate 1 + 18 Gate 2 + BiDi green. Parent
correction: the ~1.1 s left in `load_images` is NOT decode
(split timer: decode+insert 49–69 ms, exactly M44's 0.049 s)
but 304 revalidation round-trips — Wikipedia thumbnails carry
no `cache-control`, only an `etag`, so preloaded entries are
stored-but-stale and batch 2 revalidates each one. Debug goto
still exceeds the 10 s timeout. See
`docs/PRELOAD_EVALUATION.md`.

### 3.50 Engine-wide memory program (Milestone 47)

Audit first (2026-11-09, `docs/M47_PLAN.md` §0), then four fix
phases, all measured on the live Wikipedia page. Audit: steady-
state RSS ~407 MB, dominated by 1,781,116 custom-property
entries (9,181 elements × ~194 inherited customs); the +375 MB
second-navigation jump was transient double-buffering (the
fourth navigation added only ~6 MB), not a leak; a small real
retention remained (the old document root, 3 holders). Phase 1:
`ComputedStyle.custom_properties` became `Rc<HashMap>` (copy-on-
write) — live entries 1,781,116 → 8,344, RSS 420.7 → 178.2 MB.
Phase 2: drop the old style map/cached snapshot/layout tree/
paint list before `compute_map`, plus `BoaRuntime::release_
document()` (reset `HostState` to default before the runtime
drops — Boa's thread-local heap keeps ~175 native closures alive
past a plain drop, and `force_collect()` cannot break that
cycle while it is still rooted); the four drops alone moved
nothing, the release was the fix; jump +133.5 → +23.3 MB.
Phase 3: caps on the four unbounded caches — ImageCache 32 MiB
FIFO (evict before batch 2, current page protected),
`fetched_sheets`/`script_sources` per-context 64 + 32 MiB
(`CappedMap`), CookieJar 1,024, tab-history HTML last 20 entries
(`hist_html_bytes` frozen at 22,856,860 while the entry count
grows) — plus a real leak fixed (disposed contexts' sheet/script
memos); 25-navigation RSS plateaus. Phase 4: the last holder was
the dead JS realm's `document` wrapper (eager `wrap_node` in
`install_globals`); `veyra_js::force_collect()` after the old
runtime drops at both `js_runtimes` removal sites (0.8–3.8 ms
per navigation); old root → 1, `<html>` → 1; jump +23.4 →
+15.6 MB. Program totals: steady-state Wikipedia RSS 420.7 →
177.5 MB, load-2 jump +375 → +15.6 MB. Battery 882/902/882,
hashes M11 unchanged, fuzz 2000/2000, 8 Gate 1 + 18 Gate 2 +
BiDi green. Largest remaining open cost: the `values` maps
(661,032 entries) — needs its own audit + El's pick. See
`docs/MEMORY_PROGRAM_EVALUATION.md`.

### 3.51 `Element.innerText` + `namespaceURI` (Milestone 48)

M43 gap #2, closed 2026-11-10. The getter is a pure, Boa-free
style-aware walk (`veyra-js/src/inner_text.rs`): subtrees with
computed `display: none` or `visibility: hidden | collapse`
are skipped (script/style/head fall out via the UA sheet, with
no layout involvement); block boundaries emit `\n`; `<br>` is
always `\n`; `<img alt>` is inline text; `<textarea>` renders
its default value; `<input>`/`<select>` render nothing;
`white-space` pre / pre-line / normal follows the effective
(inherited) value. The setter mirrors `set_text_content`
(split on `\n`, join with `<br>`, one merged childList
record). No style hook installed → the `checkVisibility`-
class `TypeError`, never a silently wrong empty string. The
`namespaceURI` getter was required by the driver contract:
Playwright 1.65.0's `locator.innerText()` throws "Node is not
an HTMLElement" unless the namespace is the XHTML one, so the
getter maps Html/Svg/MathMl to the three standard URIs
(`null` for Document). The walk is style-based, not
layout-based — an honest approximation: no line-breaking,
floats, or `text-transform`, and whitespace collapsing does
not cross node boundaries (a `" \n"` artifact is visible in
real Hacker News output — pinned by a test, follow-up named).
Gate 1 Playwright `playwright-innertext.mjs` green (16
steps, real `locator.innerText()` path); Gate 2 raw CDP
green; the M43 probe now reports `innerTextPresent: true`
on example.com and Hacker News. Battery 908/928/908, hashes
M11 unchanged, fuzz 2000/2000, 8 Gate 1 + 18 Gate 2 + BiDi
green. See `docs/INNERTEXT_EVALUATION.md`.

### 3.52 `localStorage` + `sessionStorage` (Milestone 49)

M43 gap #3, closed on the engine side 2026-11-10. Web
Storage is pure-Rust state (`veyra-js/src/storage.rs`):
one insertion-ordered `Store` per (area, origin), byte
accounting, 5 MiB quota per (area, origin); `StorageMaps`
keys local stores by (browser context, origin) and
session stores by (tab, origin); the engine owns one
`Rc<RefCell<StorageMaps>>`, installs a `StorageHook` in
`setup_js_for`, and drops stores on context dispose /
tab close / `clear_data`. Persistence is in-memory only.
`origin_of` is a small pure function (http(s) only,
lowercase host, default-port strip; `file:`/`about:`/
`data:` → opaque origin, which throws a `SecurityError`
`TypeError` at global-access time). The bindings are a
`Proxy` per area (six traps, each re-resolving the store
through the hook on every call): `get` returns the
stored value or defers to the target; `set` writes any
new string key through to the store (quota-checked),
which is what makes indexed assignment work;
`deleteProperty` removes from the store; `ownKeys`
returns the store keys in insertion order — this is
what Playwright's StorageScript collect depends on
(`Object.keys(localStorage)`). The per-key-accessor
design in the plan failed Gate 1 step 3 and was
replaced wholesale by the Proxy. Driver contract:
Playwright 1.65.0 never calls the CDP Storage domain
(0 hits for `getDOMStorageItems`), so none was built;
BiDi needs nothing new. `context.storageState()`
collect on a navigated context returns both origins
with their items (M42 F2 closed on the read side).
**Limitation:** `browser.newContext({ storageState })`
restore is blocked by two pre-existing gaps, not
storage — `Network.setCacheDisabled` -32601 (request
interception is unimplemented; `Fetch.enable` would be
next) and the missing `indexedDB` global (the restore
prologue throws before the `setItem` lines). Both are
named follow-ups. Also recorded: no `defineProperty`
trap, no `storage` event, no disk persistence. Gate 1
`playwright-storage.mjs` green (12 steps), Gate 2 raw
CDP green; battery 923/943/923, hashes M11 unchanged,
fuzz 2000/2000, 9 Gate 1 + 20 Gate 2 + BiDi green. See
`docs/STORAGE_EVALUATION.md`.

### 3.53 Request interception — CDP `Fetch` domain (Milestone 50)

M49's restore blocker, half-closed 2026-11-10. The engine is
synchronous and the interception decision comes from the CDP client,
so the hook is a BLOCKING question: `InterceptionHook = Box<dyn
FnMut(InterceptQuery) -> InterceptDecision + Send>` (mirror of
`NavigationHook`), types in `veyra-resource/src/intercept.rs`
(`InterceptQuery { url, method, headers, resource_type,
network_request_id }`, `InterceptDecision` Continue / Fulfill /
Fail, `url_pattern_matches` — Chrome Fetch urlPattern, `*` any
sequence, `?` one char). The hook sends a
`TargetEvent::FetchPaused` carrying a fresh `mpsc::Sender` and blocks
on the paired receiver; the devtools server checks the owning
session's patterns (match → forward `Fetch.requestPaused` + store the
sender in the connection's pending table; no match → `Continue`
immediately; no Fetch enabled → ignore). Fail-open is structural:
dropping the sender closes the channel and the hook treats a closed
channel as `Continue`; `Fetch.disable` / session close / disconnect
resolve pending interceptions to `Continue` explicitly. There is no
actor command for interception — the engine thread is blocked in the
hook, so any reply-needing command would deadlock. Instead a shared
`Arc<Mutex<HashMap<u64, usize>>>` refcount per target (created in
`EngineActor::start`) is written synchronously by the server on
`Fetch.enable` / `Fetch.disable` and read by the engine thread in
`navigate_on_tab`, which installs the hook only for armed targets.
The await pump threads the WS stream through (`run_connection` →
`handle_message` → `dispatch` → `await_with_live_events`): a third
select arm dispatches Fetch continue/fulfill/fail/disable inline
mid-navigate (resolving a pause does NOT end the navigate await);
other messages buffer on the `Connection` and replay after the wait,
in arrival order. Ids are minted by the engine (`next_request_id`,
`req-N`) in `fetch_many_logged` only when the hook is installed, stored
on `ResourceRequest.request_id`, attached to the outcomes; the
`NetworkLog` chain is split (`record_request_started` + rest) so the
`requestWillBeSent` event fires live before the hook — the driver
buffers a pause whose willBeSent has not arrived, and the engine
cannot emit it while blocked, so the order is load-bearing. The loader
consults the hook in `fetch_many` phase 2 (after eligibility — `data:`
inline, scheme check, cap — so the hook never sees a request the
loader would not fetch): Continue joins the batch (possibly
re-targeted / re-headed), Fulfill places a synthetic `HttpResponse`
in that slot (no client call), Fail places `NetError::Aborted` /
`NetError::Io`. A Fulfill still flows through `finish()` MIME/caps
checks. `FetchRequest` gains `headers` + `use_cache`; the trait
default honours both; `HyperClient::fetch_many` passes both into
`fetch_async`. `Network.setCacheDisabled` is real per-tab state
(`cache_disabled_tabs: HashSet<u64>`; `use_cache: false` skips cache
read AND write) via `EngineCommand::SetCacheDisabled`;
`Network.clearBrowserCache` clears the tab's context HTTP cache
(new trait method `clear_cache_for_context`) via
`EngineCommand::ClearBrowserCache`. `start_preload` returns early
when a hook is installed (a preloaded cache entry would let the
loader skip the pause). Response-stage patterns are an honest -32602
(the sync engine cannot pause a response); unknown requestId -32602.
**Limitations (documented):** redirects after a continue are NOT
re-paused; a route handler cannot override the `Cookie` header;
`clearBrowserCache` clears the context partition, not the whole
browser cache; `setCacheDisabled` sent mid-navigate queues until the
navigate completes. Out of scope: `browserContext.route()`, JS
`fetch()` interception, `Fetch.getResponseBody` (0 driver hits),
auth. **Plan correction:** full `storageState` restore end-to-end is
unachievable in M50 — the restore prologue throws on the missing
`indexedDB` global before the `setItem` lines — so Gate 1 step 8
asserts the interception half only (restore fails with the IndexedDB
error, not the M49 `setCacheDisabled` error); full restore is M51's
headline. Gate 1 `playwright-intercept.mjs` green (8 steps: continue
/ fulfill / abort, non-matching loads, `data:` never pauses, disable
flows, document fulfill, restore fails with the IndexedDB error);
Gate 2 `cdp-intercept.mjs` green (pause shape +
willBeSent-before-pause ordering, continue/fulfill/fail, -32602s,
pattern filtering); battery 935/955/935 (+12 tests exactly), hashes
M11 unchanged, fuzz 2000/2000, 12 Gate 1 + 22 Gate 2 + BiDi green.
Recorded at the gate, not built: Veyra binds no
`HTMLImageElement.complete` / `naturalWidth` / `.src`. See
`docs/INTERCEPTION_EVALUATION.md`.

## 4. Data flow (Milestones 1–10)

```text
URL (http/https) ──► resolve_input ──► HyperClient (Tokio runtime,
    owned, block_on per fetch) ──► hyper + rustls ──► HttpResponse
                                                              │
HTML text ──► tokenizer ──► tokens ──► tree builder ──► Document (veyra-dom)
                                                              │
CSS text ──► CSS tokenizer ──► CSS parser ──► Stylesheet ─────┤
                                                              ▼
                                   StyleEngine (UA + author + inline)
                                              │
                                              ▼ computed styles per element
                                   LayoutEngine (build tree → layout passes)
                                              │
                                              ▼ layout tree + geometry
                                   PaintEngine (display list, cached + dirty)
                                              │
                                              ▼ display list
                              Compositor (layers, damage, scheduler, backend)
                                              │
                                              ▼
                                   SoftwareBackend (tiny-skia) ──► Pixmap / PNG
                                              │
                                              ▼
                                              Engine API ──► embedder / CLI
```

JS (M7, same thread as the DOM, never async):
```text
inline <script> ──► BoaRuntime (boa_engine 0.22) ──► bindings
    (window/document/console/timers/Event) ──► DOM mutation
    ──► HostState.mutated ──► Engine::note_dom_mutation()
    ──► style → layout → paint → compositor dirty chain
    ──► next composite_now() re-renders the change
```

The network fetch happens BEFORE the HTML pipeline: the engine
fetches bytes, then feeds them to the same parser as a local file.
Since M8, the HTML pipeline itself fetches subresources: after
the document parses, `Engine::load_subresources` runs
synchronously inside `load_html` / `navigate` — external
stylesheets first (so the first style pass sees them), then
external script sources (so `run_scripts` can run them), then
images (after the first style pass, so `background-image` URLs are
known), then decoded sizes into layout and decoded pixels into
paint. A failed resource is recorded in `resource_errors()` and
never stops the page. The sync/async boundary is the `HyperClient`
runtime: the engine never awaits, and async code never touches
the DOM (single-threaded `Rc<RefCell>` by construction). Loading
is synchronous and blocking — a slow subresource stalls the whole
load, bounded by the client's 10 s connect / 30 s total timeouts;
there is no concurrent loading in M8.

Future phases insert, in order: CSS parse/style →
paint/display-list → compositor surface → platform window. The
JS runtime is already bound to the same `Document` (M7); the
resource loader (M8) now feeds it external scripts, stylesheets
and images, and the `fetch()` hook; layout hardening (flex/grid)
landed in M9; **ES modules landed in M10** (URL-based loader,
same-origin, deferred queue, Test262 subset 99.8%). **M11
(performance pass)** changed no pipeline stage: style compute
got allocation-free structural pseudos + a per-pass sibling
cache (`MatchContext`) + compiled sheets with a rule index
(`veyra-style/src/compiled.rs`, pre-filter only), and the
layout build shares styles via `Rc<ComputedStyle>`
(`LayoutNode.style` is an `Rc`; the only mutation, margin
collapsing, is copy-on-write via `Rc::make_mut`). Style
compute 190.53 → 19.52 ms, layout-10000 198.52 → 66.24 ms
(`docs/PERFORMANCE_EVALUATION.md` §3.6). **M12** added the
observability + responsive threading without changing the
pipeline shape: per-phase exclusive layout timers
(`probe_stats.rs`: tree-build / layout / block / inline /
margin / flex / grid; thread-local, `veyra bench --profile`),
a `Viewport` threaded through style compilation
(`compile_sheets(sheets, viewport)` evaluates `@media` once
per viewport — the per-element path never sees a media
condition), `Engine::resize(w, h)` (no-op on an unchanged
viewport; layout always dirty, styles dirty only when the
sheet set is media-dependent, detected by a semantic probe
over 4 extreme viewports), and `window.innerWidth/innerHeight`
getters on the Boa global object reading the runtime's
`HostState::viewport`. Media per-resize 7.56 → 4.56 ms
(−40%): pre-sized style maps + hand-rolled FxHash for
`ComputedStyle.values` + a provably-correct grid probe skip
(definite absolute height + no baseline alignment in the
container). Inline line breaking (42–47%) and margin
collapsing (~18%) remain the dominant layout phases —
undecomposed below the phase level, targets for the next
performance step (`docs/PERFORMANCE_EVALUATION.md` §§7–8).
**M14** finished the decomposition and answered the
real-text question: 4 sub-phase sensors (`probe_stats.rs`,
11 → 15 phases: `MarginResolve` / `MarginWalk` /
`InlineSetup` / `InlineAtomic`) plus a real-text bench
mode (`veyra bench --real-text`, feature `real-text`;
`RealFontMeasurer` built once per process, `face_count()`
printed, 0 faces aborts; without the feature the flag
fails loudly). Findings: with real fonts measurement is
91.4% of the layout pass (95.3% of inline), and inside
measurement the `rustybuzz::Face::from_slice` re-parse
is 72.6% (36.3 µs/word) vs shaping 22.6% — so M15 is
measurer caching (face cache first), not the `leaf_path`
Path Arena. Margin resolve+walk explain 72% of the
margin-attributed time; the inline remainder (19.3% of
inline) is nested-timer overhead, not unmeasured work
(`docs/PERFORMANCE_EVALUATION.md` §10,
`docs/REALTEXT_EVALUATION.md`). One enabling fix:
`RealFontMeasurer::new()` maps generic families to
installed fonts — fontdb's defaults are Windows names
(Arial, …) that never match on Linux, so "sans-serif"
(the default family) previously never resolved.
**M15** killed the 72.6% re-parse: the face cache
(`text.rs`, `CachedFont { face: rustybuzz::Face<'static>
}`) leaks the font bytes once per distinct font file
(`Box::leak`, safe Rust, zero `unsafe`, zero new
dependencies), dedupes by font identity (`fontdb::ID`,
`Copy + Hash` — the plan's "FaceId" name does not exist
in fontdb 0.21), builds the face eagerly at resolve
time, and reads metrics off the cached face via `Deref`
to `ttf_parser::Face` (bit-identical, no revert needed).
Leak accounting is mandatory: `leaked_font_bytes()`,
printed by the bench in real-text mode (1,468,640 bytes
in the bench = DejaVu Sans + DejaVu Sans Bold,
byte-exact); bound ≤ the sum of the distinct font files
resolved during the process lifetime. Known limit: if
webfonts ever land, this leaks per distinct downloaded
font and will need an evicting cache. Result (one
session, median of 7): real-text layout-10000 946.63 →
**235.20 ms/run (−75.2%)**, face-parse 3,886.90 ms →
**0 in the timed runs** (parsed once per font in warmup),
shape 1,238.12 → 1,027.72 ms, metrics −92%. Shape is
now 93.5% of the measurer counters — that forces M16
(Word Cache). `docs/PERFORMANCE_EVALUATION.md` §11,
`docs/REALTEXT_EVALUATION.md` §10.

**M16** killed the 93.5% shape: the word cache
(`text.rs`, `WordCache` inside `RealFontMeasurer`, next
to the M15 face registry) memoizes shaped widths per
`WordKey = (word: Rc<str>, font_size_bits: u32, face_id:
fontdb::ID)` — the key El approved; size stays in the
key (deliberate, see `docs/M16_PLAN.md`); the face id is
the resolved `fontdb::ID` carried on `CachedFont`, so
"sans-serif" and "DejaVu Sans" share one entry.
`measure_text` resolves, then checks the cache; only the
real (shaped) path is cached. `char_widths` is untouched
and uncached (no layout call sites; splitting it would
change shaping semantics). Bound: CAP 16,384 entries,
clear-on-full (no LRU), worst case ≈1.6 MB; evictions
tracked and printed by the bench (0 in the bench).
Counters (`word_cache_hits` / `misses` / `clears`) extend
`MeasurerStats` and print per fixture + cumulative; the
timed-run hit rate reads 100.0% because warmup populates
the map and counters reset after warmup (same design as
M15's face-parse = 0; cold arithmetic: ≈94.9% single
cold run on layout-10000, ≈85.7% over 7 cold runs on
layout-inline). Result (one session, median of 7):
real-text layout-10000 239.44 → **82.91 ms/run
(−65.4%)**, shape 98,000 calls → **0 in the timed runs**,
measurement 71.8% → 27.0% of the pass. What is next,
forced by these numbers: resolve is now 79.2% of the
measurer counters (36,400 calls/run; prime suspect the
`to_ascii_lowercase()` String alloc per `resolve_inner`
call — unproven until measured), so the next milestone
candidate is a resolve fast path, starting with a
measurement. `docs/PERFORMANCE_EVALUATION.md` §12,
`docs/REALTEXT_EVALUATION.md` §11.

**M17** profiled `resolve()` first and built ONLY
because the numeric gate passed: Fase 1 sub-counters
(`Cell<u64>`, M14 pattern) split the hit path into
key-build 121 ns/call (19.6%), lookup 213 ns/call
(34.6%), residual 282 ns/call (45.7%, measured — the
instrumentation itself); the two extra `Instant` pairs
add ~412 ns/call, ~8× the plan's ~50 ns estimate
(one pair costs ~120–140 ns on this VM). The gate
passed under both coherent readings (true work
key+lookup = 112 ns/call = 54.9% of the real 204
ns/call; sub-counter reading 54.2%). The fix the split
chose is candidate 2: a 1-entry last-resolve memo
(`text.rs`, `last_resolve: RefCell<Option<(Rc<str>,
u16, Rc<CachedFont>)>>` in `RealFontMeasurer`),
checked at the top of `resolve_inner` before the
key-build, pointer fast path ONLY with a contents
fallback (pointer equality alone is wrong for the same
family from two allocations), only `Some` results
memoized, `memo_put` on BOTH the miss path and the
map-hit path (the map-hit early return originally
bypassed it — found by the micro-benchmark). No
staleness possible: the fontdb is fixed at
construction. Result (two runs, median of 7):
real-text layout-10000 82.91 → **76.25–77.73 ms/run**,
resolve 7.4 → **3.34–3.78 ms/run**, key/lookup calls
36,400 → **1,400/run (−96.2%, memo-hit rate 96.2%)**;
the 1,400 misses/run are exactly 2 per paragraph (the
fixture's `<b>bold</b>` weight switch 400 ↔ 700 — a
2-entry memo is a candidate for later, not built).
What is next, forced by these numbers: resolve is no
longer the story (measurer counters sum to 5.45
ms/run); the next tier is **tree-build (11.23 ms/run)
and segmentation (11.22 ms/run)**, essentially tied.
`docs/PERFORMANCE_EVALUATION.md` §13,
`docs/REALTEXT_EVALUATION.md` §12.

**M18** profiled BOTH top phases and fixed NEITHER: a
second `SubTimer` stack in `probe_stats.rs` (aggregate
`Cell<u64>` counters, M14 pattern — never `PhaseTimer`s
below phase level) splits tree-build into style-index
(0.88 ms/run, 6.3%), text-convert (2.12, 15.1%),
children-clone (0.88, 6.3%) and a **72.3% residual**
(node assembly: `style_for` HashMap gets, borrows,
`LayoutNode` construction, pushes), and segmentation
into tokenize (6.54 ms/run, 48.6%), recursion (7.63,
56.7%) and a **−5.4% residual** (the buckets over-count
the phase by ~74 ns per sub-timer pair — a probe
artifact, not unmeasured work; see
`PERFORMANCE_EVALUATION.md` §14.4). The decision gate
is per suspect and applies to the FIXABLE cost, not the
bucket share: text double-copy 0.21 ms/run (1.7%), tag
lowercase 0.27 (2.1%), style-index 0.88 (6.3%),
children-clone 0.88 (6.3%) — ALL fail (≥10% AND ≥1.0
ms/run required). The `style_index` itself is
structurally necessary (`StyleMap::get` is a linear
scan). The sub-counters STAY: the segmentation ones are
M19's profiling basis, the tree ones are the baseline
for a future restructuring of the 72% residual, and the
overhead is measured and reported (tree-build +1.33
ms/run, segmentation +1.83 ms/run in the Fallback
bench). What is next, forced by these numbers: **M19 =
tree-build residual, profiling-first** — this OVERTURNS
the segmentation-first decision: the segmentation
candidates total ~1.06 ms/run fixable, below the
verifiable bar, while the tree residual is 10× bigger
and unprofiled (`docs/PERFORMANCE_EVALUATION.md` §15).

**M19** decomposed the tree-build residual with five
new sub-buckets (same `SubTimer` machinery; the two
`style_for` sites timed separately so the duplicate-get
hypothesis is directly measurable) and fixed NOTHING —
every bucket failed its gate on FIXABLE cost: collect
1.63 ms/run (8.1%; no fix removes the collect-site get),
build 0.73 (3.7%; fixable ~0.35 ms/run — the duplicate
get is warm and cheap because the first get warms the
cache), resolves 3.22 (16.0%; passes the size gate but
has NO fix — all four values are used), node-build 0.46
(2.3%; fixable ~0.13 ms/run; the arena candidate does
not remove field initialization, and `LayoutNode::new`
allocates nothing), wrap 0.81 (4.0%), resid-of-resid
9.05 (45.1%; ~4.14 ms of it is probe bookkeeping
outside the measured intervals — the full SubTimer cycle
is ~177 ns but only ~72 ns lands inside a bucket — and
~4.9 ms is diffuse untimed work: loop/recursion/call
overhead + cache misses). The micro-benchmark also
proved tight-loop unit costs are hot-key lower bounds:
real lookups cost 3–6× more (cold keys/styles). The
layout pass is now proven diffuse at the bottom in every
phase; further gains need RESTRUCTURING, not named
fixes. What is next, forced by these numbers (§15.6):
segmentation sub-profiling (the §14 plan, still undone),
counter restructuring, or stop optimizing layout and
build DevTools/shells.
`docs/PERFORMANCE_EVALUATION.md` §15,
`docs/REALTEXT_EVALUATION.md` §14.

**M20** sub-profiled segmentation from the inside —
the last named unprofiled chunk — with two new timed
sub-buckets (`seg-char-scan`, `seg-frames`) and
derived estimates for atom-build / prologue / replace /
recur-mech, and fixed NOTHING: every bucket failed
its gate on FIXABLE cost. The split (layout-10000,
both modes agree within ~1% of share): tokenize 4.65
ms/run (28.5%), recursion 6.67 (40.9%), char-scan
3.76 (23.1%), frames 0.67 (4.1%), seg-of-seg 0.54
(3.3%). The gate reading is on real work, not bucket
totals: char-scan's bucket passes the size gate but
its fixable cost is the real scan (~0.09 ms/run —
~39,900 chars × 2.3 ns/char); the 2.98 ms/run derived
exclusive is measurement-timer bookkeeping inside the
loop, and no scan restructure removes word-measure
timers. Atom-build's Path Arena price (0.59 ms/run)
confirms the M18 pricing (0.57) and stays demoted;
prologue 0.24, frames 0.67, replace-placeholder 0.41,
recur-mech real work ~0.3–0.5 — all fail both
thresholds. At the current timer density the buckets
are dominated by probe bookkeeping (SubTimer outside
1.91 ms/run + PhaseTimer outside [1.43, 5.23] ms/run
inside segmentation alone); derived real work sums to
~1.96 ms/run of a ~14.8 ms/run phase. Fase 1 also
found and fixed a real bug in the probe machinery:
`SubTimer` nested 3 levels deep double-counted (its
drop added the child's EXCLUSIVE time to the parent —
correct at 2 levels, leaks the grandchild at 3+), which
corrupted M18's segmentation split (recursion 7.63 was
inflated by leaked descendant tokenize) and supersedes
M18 §14.4's explanation of the negative seg-resid;
the fix propagates children's TOTAL elapsed +
measurement delta and is identical at 1–2 levels, so
all M18/M19 bucket values are unchanged. **M20 closes
the layout-profiling arc by design**: every named chunk
has been profiled from the inside and came back diffuse
at the bottom; the layout pass is at its structural
floor for this architecture, and further gains need
RESTRUCTURING, not named fixes. The next milestone is
DevTools/shells (Phase 6) unless El picks otherwise.
`docs/PERFORMANCE_EVALUATION.md` §16,
`docs/REALTEXT_EVALUATION.md` §15.

## 5. Concurrency model (target)

- One **page task** per tab on the main engine thread; parsing and layout
  are incremental and never block input handling.
- Networking and JS jobs run on a Tokio runtime in a separate thread and
  post tasks back — never touch the DOM directly from another thread.
  (M7 reality, recorded honestly: JS runs on the SAME thread as the
  DOM — Boa has no interrupt/timeout, and `Rc<RefCell>` DOM cannot
  cross threads. Timers are driven by the caller's `tick_js(now)`;
  there is no background JS thread. The Tokio side of this contract
  still applies to networking only.)
- Milestone 1 is single-threaded; this section is the contract future
  phases must satisfy, not a claim about the current code.
- **M21 reality (DevTools):** the engine thread is the one
  place the "separate thread, never touch the DOM directly"
  rule is fully real — the CDP server runs on tokio threads
  and reaches the engine ONLY through the actor's mpsc
  channel (serial commands, oneshot replies). The engine
  thread is the DOM's only thread; there is no second
  engine thread and no concurrent engine access.

## 6. Known architectural gaps (post-M1 validation, 2026-11-06)

| Gap | Consequence | Phase |
| --- | --- | --- |
| No template insertion-mode stack | Nested templates, `<col>` in templates, template-in-table subtleties diverge (template.dat 53.7%) | 1 hardening / 2 |
| No framesets | `<frameset>`/`<frame>` parse as ordinary elements (plain-text-unsafe.dat 33.3%) | 2 |
| Script-data tokenizer states incomplete | Double-escaped `<!--<script>` and unterminated `</script` diverge (scriptdata01.dat 66.7%) | 1 hardening |
| `<svg><title>` markup as RCDATA | Markup inside an SVG title is text, not elements | 1 hardening |
| No `document.write` / scripting flag interaction | Inline `<script>` executes in M7, but `document.write` does not exist (calling it is a `ReferenceError` — the `document` object has no such method) | 4 |
| Events: no capture phase, no `stopPropagation` | ~~`dispatch_event` is target+bubble only~~ — implemented in M7 (capture phase + `stopPropagation()` in `veyra-dom`; `stopImmediatePropagation` still missing) | 4 |
| No GPU surface / no window | The compositor presents to a `Pixmap` (PNG output exists); there is no window and no `wgpu` adapter in this sandbox | 2 (shell) |
| Per-node style invalidation | ~~DOM mutations do not notify the engine; shells must call `mark_styles_dirty()`~~ — JS mutations notify via `Engine::note_dom_mutation()` (M7); direct Rust-side DOM mutation still needs `mark_styles_dirty()` | 2 |
| @media evaluation | Only empty/`all`/`screen` apply; other conditions skip the rule | 2 |
| Cascade layers / user origin | Not implemented; `@layer` parses as an unknown at-rule | 2 |
| No networking | ~~`http(s)` navigation is an explicit error~~ — implemented in M6 (`veyra-net` + `Engine::navigate_network`); subresource loading implemented in M8 (`veyra-resource` + `Engine::load_subresources`) | 3/4 (M6 done; M8 done) |
| No sandboxing / process isolation | All tabs share one process (documented in SECURITY.md) | 7 |
| DOM is `Rc<RefCell>` | Single-threaded by construction; a `Send` redesign is required before multi-threaded layout | 2/7 |
| DOM depth capped at 512 | Pathological nesting is truncated with a diagnostic (deliberate safety bound; spec has no cap) | — |

Closed by the validation phase (were gaps at M1): adoption-agency
algorithm, foster parenting, SVG/MathML namespaces + foreign
content, full named-entity table, ruby rules, fragment §13.4 model
(insertion-target redirection, namespace-aware scope checks).

## 7. Environment verified 2026-11-06

- `rustc 1.99.1 / cargo 1.99.1` — installed in this workspace during
  Phase 0 (no Rust toolchain existed before).
- No Android SDK/NDK in this environment; no GTK4 dev packages.
  Android and Linux shells are therefore **not started**; their absence
  is recorded, not worked around with stubs.
- 4 CPU cores, ~7.7 GiB RAM — adequate for the engine; Android emulator
  builds will need El's machine or CI.
### 3.54 IndexedDB (Milestone 51)

M49's restore blocker, fully closed 2026-11-10. Per (context, origin),
in-memory only: the engine owns one `Rc<RefCell<IdbMaps>>` (`Engine.idb_maps`,
init at construction); the hook is installed in `setup_js_for` (captures
the tab's context id + tab id; the origin is derived per call from
`document_url` via the M49 `origin_of`). Cleared on
`dispose_browser_context` / `clear_data`; tab close drops nothing
(per-context, NOT per-tab). Values are stored as cloned `IdbValue`
(structured-clone-like) — NOT by reference: a host `JsValue::Object`
points into the creating realm's `__veyra_refs`, which dies on navigation
(M47 `force_collect`) while `IdbMaps` outlives realms, and realm-local ids
are reused. Mutations apply synchronously to the Rust store; only event
delivery is async (Boa GenericJob, M23 pattern) — every request's
`success`/`error` fires on a LATER turn, which is load-bearing (the
driver attaches listeners after `open()` returns). `databases()` returns
a real `Promise` (via the `Promise.resolve` helper). Open version rules:
absent → open current or create v1; greater → `upgradeneeded` then
success; lower → error `VersionError`; 0/non-integer → `TypeError`.
`createObjectStore`/`deleteObjectStore`/`createIndex`/`deleteIndex`
legal ONLY inside `upgradeneeded` (else `InvalidStateError`).
Transactions commit at the next *task*, not at request completion —
Boa's `SimpleJobExecutor` drains promise jobs in snapshot batches
*before* generic jobs each iteration, so the commit job defers TWICE
(hop 0 schedules hop 1, hop 1 commits, both re-check `pending == 0 &&
active`); a one-hop deferral still committed too early for the driver's
collect (`objectStore.index(name)` in a `Promise.all` continuation).
`IDBObjectStore.index()` does NOT require an active transaction (plain
lookup). Tier 2 landed beyond the plan: `put`/`delete`/`clear`/`count`/
`getAll`, `IDBKeyRange`, cursors (`openCursor`/`openKeyCursor`,
`continue()`), index reads, dotted keyPaths, `transaction.oncomplete`.
NOT landed (named follow-ups): cursor `advance()`/`delete()`/`update()`,
`onversionchange`, `deleteObjectStore` gate coverage. Residual limit: a
continuation chain three or more microtask hops deep before placing a
request can still outrun the two hops — Chrome commits at the next task
boundary, which Boa's executor has no equivalent of; a fully faithful
fix would need commit-at-drain-empty (a custom `JobExecutor` hook).
Gate 1 `playwright-indexeddb.mjs` green (8 steps: add/get round-trip,
`databases()` version, `deleteDatabase`, version bump + second store,
`getAllKeys`/`getAll`, cross-tab same-context visibility vs cross-context
invisibility, THE HEADLINE — `browser.newContext({ storageState })`
restores a localStorage-only state AND a state carrying IndexedDB data
with its index); Gate 2 `cdp-indexeddb.mjs` green (6 steps: opaque-origin
throw, `databases()` shape, open + `upgradeneeded` + success ordering
with the request `"pending"` synchronously after `open()`, lower version
→ error event); battery 960/980/960 (+25 tests exactly), hashes M11
unchanged, fuzz 2000/2000, 13 Gate 1 + 23 Gate 2 + BiDi green.
`playwright-storage.mjs` now reports `restoredViaPlaywright: true`
(independent corroboration). M50's `playwright-intercept.mjs` step 8
(which pinned the pre-M51 throw) was updated in the parent's DONE pass
to assert the restore succeeds (the established frozen-script
exception). See `docs/INDEXEDDB_EVALUATION.md`.


### 3.55 Navigation history (Milestone 52)

`page.goBack()` / `page.goForward()` work through the real
Playwright driver. The driver contract (re-verified from
`coreBundle.js` 1.65.0): `_go(delta)` sends
`Page.getNavigationHistory`, takes `entries[currentIndex +
delta]` (no entry → `false`, public `goBack()` returns `null`),
then `Page.navigateToHistoryEntry { entryId }`; the public API
wraps it in `waitForNavigation`, so the server must emit the
full navigation lifecycle or `goBack()` times out. Engine:
`History::go_to(index) -> bool` (bounds-checked),
`navigate_to_history_entry(tab_id, entry_id)` +
`navigation_history(tab_id)` (entry id = history index),
`load_html_no_push` / `navigate_network_no_push` — the full
load (parse → fresh `TabJs` → DCL → subresources → scripts)
with `replace_current` instead of `push`. A stored `http(s)`
entry is served from memory but the engine synthesizes the
document triplet (`record_document_from_memory`: status 200,
`text/html`, stored HTML as the body) fired live before the
load, or the driver's `waitForNavigation` returns `null`
despite landing (§3.3 diagnosis in the eval); local schemes
get no triplet. Stripped entries (beyond the 20-entry HTML
cap) re-fetch `http(s)` + replace, never push, and roll the
index back on fetch failure; local schemes are re-derived
from their URL. `Page.reload` was fixed as part of the
milestone: the CDP path had re-navigated WITH push since M21,
silently truncating the forward stack after a back —
`Engine::reload_with_loader` now re-fetches `http(s)` and
replaces, local schemes re-run stored HTML. Tier 2 landed:
CDP `Page.goBack` / `Page.goForward` and JS `history.length`
(pure read; navigation methods absent by design). NOT built:
JS history navigation API, BiDi `traverseHistory`, bfcache.
Gate 1 `playwright-history.mjs` green (8 steps: back/forward
through A/B/C, `null` at both ends, forward truncation on new
goto, per-page JS markers + fresh-realm counter, reload
preserves the forward stack); Gate 2 `cdp-history.mjs` green
(5 steps); battery 972/992/972 (+12 tests exactly), hashes
M11 unchanged, fuzz 2000/2000, 15 Gate 1 + 24 Gate 2 + BiDi
green. **Correction:** the M51 "no-default 960" was a
mislabeled second default run (workspace
`--no-default-features` leaves engine-api's defaults on via
feature unification through devtools/bidi deps); true
no-default (`-p veyra-engine-api` alone) is 67 passed / 37
failed, all 37 pre-existing js-dependent tests without a
`cfg` gate. See `docs/HISTORY_EVALUATION.md`.

### 3.56 BiDi `browsingContext.locateNodes` (Milestone 53)

`locateNodes` was "unknown method" and there was no
shared-reference infrastructure at all. M53 builds it:
an engine-side node store per tab inside `TabJs` (Weak
refs — it dies with the runtime on navigation; a dead
upgrade is `no such handle`), minting
`"shared-<tab>-<n>"`; `css` locators run through the
FULL selector engine (same as in-page `querySelectorAll`,
proven to agree by Gate 0); `innerText` locators match
against the M48 getter (full/partial, ignoreCase,
maxDepth); `context` returns `[]` (no sub-frames exist);
xpath and accessibility return `unsupported operation`
(no XPath engine, no accessibility tree); `maxNodeCount`
caps in document order; `startNodes` accept both the
sharedId and the handle shape; `script.disown` drops
the mappings (fail-fast, bare handle-id strings
accepted — that is what Puppeteer 25.16.0 sends);
`CallArgument::NodeSharedId` lets a located node be
passed back as a callFunction argument or `this`.
Tier 2 landed: `script.evaluate` returns
`{type:'node', sharedId}` for DOM node results (root
ownership only). NodeProperties carry `nodeType`,
`childNodeCount`, `attributes`, `localName`,
`namespaceURI`, `nodeValue` (text/comment only) and
`children` only when `maxDomDepth > 0`. Gate 1
`puppeteer-locate-nodes-bidi.mjs` green (7 steps — the
first test of the DOM selector flow over BiDi:
`page.$`/`$$`/`$eval`/`$$eval` work); Gate 2
`raw-bidi-locate-nodes.mjs` green (11 steps); battery
991/1011/991 (+19 tests), stub 45, hashes M11
unchanged, fuzz 2000/2000, 15 Gate 1 + 24 Gate 2 + BiDi
4/4 green. One step is deliberately M54-blocked:
`page.$('::-p-text(...)')` needs the global `Element`
(`typeof Element === "undefined"` in Veyra); the gate
machine-checks the block and fails loudly when M54
lands. See `docs/LOCATE_NODES_EVALUATION.md`.

### 3.57 Global `Element` / `HTML*` constructors + `document.createRange` (Milestone 54)

Only `Node` existed as a global. M54 adds the whole
family from one table (`HTML_ELEMENT_TABLE` drives
constructors, prototypes, and `prototype_for`):
`Element`, `HTMLElement`, one `HTML*Element` per tag
(unlisted tags → `HTMLUnknownElement`), all "Illegal
constructor", chained `Node` ← `Element` ← `HTMLElement`
← `HTML*Element`. The input value model moves off the
shared element prototype onto the input/textarea
prototypes (closing the M38 deviation: `div.value = x`
now creates an own property). `HTMLImageElement`
members read a per-tab image-state map populated at
document load (`Loaded(w,h)` or `Failed` per URL —
the cache alone cannot distinguish "failed" from
"never attempted"); `src` set after load never fetches
(single-threaded engine, synchronous evaluate).
`document.createRange()` + constructible `Range`
(boundary arithmetic, `commonAncestorContainer` with
the spec's leaf rule — both boundaries in one text node
→ the parent); a text-node range returns the parent
element's rect (text nodes have no geometry entries;
fragments are keyed by the parent element). Also:
`Element.getClientRects()` (plain-object array, no
`DOMRect`), `Element.shadowRoot` → `null`,
`Node.contains` (Playwright's text engine calls it),
and a `ShadowRoot` global (Puppeteer's PQuery checks
`instanceof ShadowRoot`; no shadow DOM exists). Gate 1
`playwright-element.mjs` green (5 steps — `text=` /
`getByText` work end to end); Gate 2 `cdp-element.mjs`
green (6 steps); the M53 `::-p-text` step-4 flip is
green. Battery 1007/1027/1007, stub 45, hashes M11
unchanged, fuzz 2000/2000, 16 Gate 1 + 26 Gate 2 + BiDi
4/4 green. See `docs/ELEMENT_RANGE_EVALUATION.md`.

### 3.58 Intrinsic form-control size (Milestone 55)

Closes the M38 finding: unstyled `<input>` laid out
800×0, `<textarea>` 0×0, so the driver called them "not
visible" and `fill()` failed. One shared helper,
`form_control_intrinsic`, gives every control a size
from Veyra's own numbers (ch = 8px at 16px, line-height
19.2px): text-like inputs `size` (default 20) × ch × 1
line; textarea `cols` (20) × ch × `rows` (2) ×
line-height; checkbox/radio 13×13; submit/reset/button
shrink-to-fit on the label (`"Submit"`/`"Reset"`
defaults, empty button → 2ch × 1 line); select height =
visible rows × line-height. The width branch (in
`preferred_widths`) and the height branch (in
`intrinsic_replaced_height`, now taking `font_size` +
`measurer`) both call the helper, so the two can never
disagree; CSS width/height still win over intrinsic.
The UA sheet gains `input, textarea, select { display:
inline-block; }` and `input[type=hidden] { display:
none; }` — no other UA change. Placement is forced by
the tree: the width branch sits before the
empty-children arm because a textarea HAS a text layout
child, and the height check runs before the children
early-return because a select HAS option children.
Select width is UNCHANGED: Veyra lays options inline
on one line, so max-content is the SUM (168 = 24+144),
not the longest — a documented divergence from Chrome
(the plan's longest-option gloss was wrong). Gate 1
`playwright-form-size.mjs` green (3 steps — `fill()` on
the unstyled input, the M38 failure end to end); Gate 2
`cdp-form-size.mjs` green (2 steps, honest key-event
fill). Battery 1012/1032/1012, stub 45, hashes M11
unchanged, fuzz 2000/2000, 17 Gate 1 + 27 Gate 2 + BiDi
4/4 green. `input[type=image]` still lays out 0×0
(needs the resource collector — follow-up). **The gap
chain M50–M55 is complete.** See
`docs/FORM_CONTROL_SIZE_EVALUATION.md`.

### 3.59 `input[type=image]` as a replaced element (Milestone 56)

The last zero-box control from M55: an `<input
type=image>` now fetches, sizes and paints exactly like
an `<img>`, through one shared predicate
(`Node::is_image_element()`) used at seven sites —
resource collection, preload scan, size feed, intrinsic
attach at tree build, layout width, layout height, paint.
The bar is parity, not new numbers: same fixture, same
src, same box, same paint (broken src behaves like a
broken img — 0x0, placeholder — no invented broken-image
size). `form_control_intrinsic` still returns `None` for
type=image; `width`/`height` attributes and CSS work
through the existing img branches. No `.complete` /
`.naturalWidth` on inputs (Chrome has none). Gate 1
`playwright-image-input.mjs` green (3 steps); Gate 2
`cdp-image-input.mjs` green (2 steps, incl. a screenshot
pixel check proving the image paints at the input's box).
Battery 1023/1043/1023, stub 45, paint 38, hashes M11
unchanged, fuzz 2000/2000, 18 Gate 1 + 28 Gate 2 + BiDi
4/4 green. Form submission still does not exist —
clicking the input navigates nowhere. See
`docs/IMAGE_INPUT_EVALUATION.md`.

### 3.60 JS `history` API + BiDi `traverseHistory` (Milestone 57)
`window.history` is complete: `length` / `state` /
`scrollRestoration` (stored attribute only), `back()` /
`forward()` / `go()` / `pushState()` / `replaceState()`, and
`popstate` on `window` (plus the first `on*` property,
`window.onpopstate`). The per-entry state is a per-tab
`Vec<Option<IdbValue>>` owned by the Engine, synced to the
history length; JS calls only enqueue `HistoryAction`s in
`HostState`, drained by `after_js_for` after the script
task — traversals never run re-entrantly from JS.
`popstate` fires from the shared traversal path (every
trigger: JS, CDP, BiDi), guarded by `landed == index`.
`pushState`/`replaceState` emit CDP
`Page.navigatedWithinDocument` and BiDi
`browsingContext.historyUpdated`, and `tab.url` follows the
entry URL; an evaluate-triggered traversal gets the full
actor lifecycle burst. BiDi `traverseHistory` unlocks
Puppeteer `page.goBack()` / `page.goForward()`. Gate 1
`playwright-history-js.mjs` green (11 steps); Gate 2
`cdp-history-js.mjs` green (11 steps); Gate 3
`puppeteer-traverse-history-bidi.mjs` green (10 steps).
Battery 1036/1056/1036, stub 45, hashes M11 unchanged,
fuzz 2000/2000, 19 Gate 1 + 29 Gate 2 + BiDi 6/6 green.
`history.state === history.state` is false for object
states (fresh conversion per read — Chrome caches); a named
follow-up. See `docs/HISTORY_JS_EVALUATION.md`.

### 3.61 Global `Document` + `getSelection` + `createTreeWalker` + `DOMRect` (Milestone 58)

`Document` is now a real global (abstract constructor over the
existing document proto); `DOMRect` / `DOMRectReadOnly` are
constructible with the spec's argument coercion, and the three
rect call sites return `DOMRect` instances with the same
numbers. `window.getSelection()` / `document.getSelection()`
return one singleton per window (copy-in / copy-out, no
aliasing). `document.createTreeWalker` implements the spec's
iterative traversal with `whatToShow` bitmask + function/object
filters. The CDP/BiDi `returnByValue` serializer has a
`DOMRect` branch (its `toJSON()` shape) so rects read by value
like Chrome. Gate 1 `playwright-selection.mjs` green (6 steps:
`selectText()` end-to-end, `screenshot({ caret: 'hide' })`);
Gate 2 `cdp-selection.mjs` green (6 steps); Gate 3
`puppeteer-selection-bidi.mjs` green (6 steps). Battery
1062/1082/1062, stub 45, hashes M11 unchanged, fuzz 2000/2000,
20 Gate 1 + 30 Gate 2 + BiDi 7/7 green. `Selection.toString()`
uses `textContent` semantics (whitespace not collapsed — a
documented approximation); `history.state` identity caching
is still open (M57). See `docs/SELECTION_EVALUATION.md`.

### 3.62 BiDi network events + `network.getData` (Milestone 59)

The BiDi server now converts the engine's `NetworkEvent`
stream into `network.beforeRequestSent` / `responseStarted`
/ `responseCompleted` / `fetchError`, one BiDi event per
engine event, each gated by its own subscription — closing
the gap M39 named in code. Redirect counts, protocol
version and cache state are stamped by the engine at
emission (not counted in the dispatch, which runs once per
connected session); the real HTTP version is threaded
from hyper through `HttpResponse` / `RedirectHop` /
`CachedResponse` to the events. `network.getData` serves
response bodies from the engine's per-tab `NetworkLog`
(the same store CDP `getResponseBody` reads) via a
request-id → tab-id routing index. The document request's
`navigation` is its loader id (null everywhere broke
`page.goto()` — Puppeteer's `Navigation` only adopts
non-null navigations); subresources are null. Gate 1
`puppeteer-network-bidi.mjs` green (7 steps:
`page.on('request'/'response'/'requestfinished'/'requestfailed')`,
`response.text()`/`buffer()` via `getData`, redirect
chain, refused host, 404, `networkidle0`, `fromCache`);
Gate 2 `raw-network-bidi.mjs` green (~200 assertions);
Gate 3 CDP network + intercept green unmodified. Battery
1072/1092/1072, stub 45, hashes M11 unchanged, fuzz
2000/2000, regressions 60/61 in the parent's run (the one
failure is the live-Wikipedia gate on a slow-network day —
release resolves in 8,206 ms, debug in 13,153 ms; not an
M59 regression). BiDi interception is still out of scope.
**Chain M56–M59 COMPLETE.** See
`docs/NETWORK_BIDI_EVALUATION.md`.

### 3.63 BiDi network interception (Milestone 60)

`network.addIntercept` / `removeIntercept` / `continueRequest` /
`provideResponse` / `failRequest` over the shared M50 engine hook —
no engine or CDP change. Two mechanisms make it work. (1)
Hold-and-replace: the RWS-derived `beforeRequestSent` is held keyed
by request id (per-session `held` map on `Session`); the
`FetchPaused` arm emits it mutated to `isBlocked: true` +
`intercepts: [...]` and stores the `decision_tx` in the session's
`pending` map under the NETWORK request id (the id Puppeteer sends
back); the first response/error event for a held id flushes it
unblocked first (never-paused cases: `data:` URLs, unsupported
schemes, memory-served traversals). (2) The live-event pump
(`pump_handle_text` in `server.rs`): the old connection loop drained
broadcast events only after a command's response, and a paused
navigate never resolves until the client answers — a deadlock.
The pump wraps every command's dispatch future in a biased select
(dispatch / broadcast / socket / shutdown); blocked events go live,
everything else defers, decisions are answered inline, close and
shutdown fail open. Per-session intercept state (`intercepts`,
`armed_targets`, `held`, `pending`) lives on `Session` via
`SessionStore`. The blocked event is sent regardless of the
`network` subscription (must-deliver control message). Gate 1
`puppeteer-network-intercept-bidi.mjs` 8 steps, 28 assertions
(`setRequestInterception` + `page.on('request')` — CORRECTION:
`page.route()` does not exist in Puppeteer-core 25.16.0; the plan's
premise was wrong, the wire behaviour is identical); Gate 2
`raw-network-intercept-bidi.mjs` 54 assertions; Gate 0 BiDi lib
35/35 (10 new). Gate 3 CDP intercept/network green unmodified.
Battery 1082/1102/1082, stub 45, bidi 56, devtools 106, hashes M11
unchanged, fuzz 2000/2000, regressions 61/62 in the parent's run
(the one failure is the live-Wikipedia gate on a slow-network day —
release resolves in 7,162 ms, the fastest sample yet; not an M60
regression). See `docs/NETWORK_INTERCEPT_BIDI_EVALUATION.md`.

### 3.64 BiDi response-phase interception (Milestone 61)

`network.addIntercept` accepts the `responseStarted` phase; a blocked
`network.responseStarted` (`isBlocked: true` + `intercepts`) is answered with
`network.continueResponse` (optional status / header overrides — headers REPLACE,
spec step 9), `network.provideResponse` (full body replacement), or
`network.failRequest` (`ERR_ABORTED`). One hook consulted twice (document in
`navigate_network_impl` after the fetch, subresources in `fetch_many_with_hook`
phase 3); the pause gates consumption, not the wire (the full response is in
memory — no streaming split). The BiDi server builds the blocked event from the
pause (`TargetEvent::ResponsePaused`) and suppresses the later `ResponseReceived`
conversion for that id. The RWS hold is phase-agnostic (any intercept covering the
target holds it) and the pump sends a batch containing a blocked event live IN
FULL — otherwise a response-only intercept's blocked `responseStarted` arrives
before its `beforeRequestSent` and the driver cannot route it. CDP auto-continues
response pauses (no response-stage Fetch support). Puppeteer 25.16.0 has no
`continueResponse` API, so the Puppeteer gate drives decisions via
`connection.send`; the raw-BiDi gate is primary. Battery 1094/1114/1094, stub 45,
bidi 63, devtools 106, hashes M11 unchanged, fuzz 2000/2000, regressions 65/66 in
the parent's run (the one failure is the live-Wikipedia gate on a slow-network
day — release resolves in 4,949 ms; not an M61 regression). See
`docs/NETWORK_RESPONSE_BIDI_EVALUATION.md`.

### 3.65 BiDi cache control (Milestone 62)

Cache behaviour is engine-owned, server-shared: the BiDi arm `network.setCacheBehavior` (dispatch.rs) validates (`cacheBehavior` required enum `"default"`/`"bypass"`; `contexts` optional, absent = all live targets via `list_targets`; unknown context → `no such browsing context`) and calls the same `EngineActor::set_cache_disabled(target, disabled)` the CDP `Network.setCacheDisabled` handler uses. The engine flag (`cache_disabled_tabs: HashSet<u64>`) gates three paths: the document fetch (`fetch_raw_with_headers_no_cache` when set), the subresource batches (`fetch_many_logged` passes the flag into `fetch_many_with_hook` on BOTH branches — the non-intercepted branch previously called plain `fetch_many`, which hardcodes `cache_disabled: false`, so the flag was silently ignored for subresources), and the preload thread (`start_preload` returns early when the active tab's cache is disabled — a bypass fetch neither reads nor writes the cache, so preloading could only warm a cache the bypass never reads, and on a cold cache it double-fetched). The arm adds no session state and no pump involvement (it is not a network decision). A tab created after the command defaults to cache enabled (per-context semantics; the client re-sends). Battery 1096/1116/1096, stub 45, bidi 65, devtools 106, hashes M11 unchanged, fuzz 2000/2000, regressions 68/68 in the parent's run. See `docs/NETWORK_CACHE_BIDI_EVALUATION.md`.

### 3.66 Interception follows new tabs (Milestone 63)

Intercepts are per-session state in `veyra-bidi` (`Session.intercepts: HashMap<String, Intercept>`, `armed_targets: HashSet<u64>`). An `Intercept` keeps its `contexts` AS SENT (`Option<Vec<String>>`, `None` = all). The M60 design snapshotted the live targets at add time; the spec's model is non-snapshot, so M63 adds the missing piece in the per-session forwarder: the `TargetEvent::Created` arm (dispatch.rs:2501) — which sees EVERY target creation, including CDP/other-session creates — pushes the new target id into every intercept of that session whose `contexts.is_none()` and does not already contain it, then calls `rearm_session` only when changed. `rearm_session` (dispatch.rs:397) recomputes `armed_targets` as the union of all intercepts' `targets`, diffs it, and syncs the actor refcount (≤1 unit per target per session) via `EngineActor::set_interception_enabled`. Explicit-`contexts` intercepts never auto-arm, and arming is per-session: a second session's tabs are untouched. Downstream, nothing changes: the RWS hold (`session_arms_target`) reads `armed_targets`, so a newly armed tab's first navigation is held like any armed tab; the `FetchPaused` arm, removeIntercept, session-end fail-open, and the live-event pump are all unchanged. No engine, CDP, loader, or protocol change. Battery 1100/1120/1100, stub 45, bidi 69, devtools 106, hashes M11 unchanged, fuzz 2000/2000, regressions 70/70 in the parent's run. See `docs/NETWORK_ROUTE_BIDI_EVALUATION.md`.

### 3.67 BiDi auth interception (Milestone 64)

The auth pause is the third hook consult per request, and it gates consumption, not the wire (the 401 body is already in memory). The engine consults the M50 interception hook after the M61 response consult on both paths — the document in `navigate_network_impl` (after the fetch, before `last_http_status`, the MIME gate, and any `record_document_*` call) and each subresource in `fetch_many_with_hook` phase 3 (after the response consult, before the ≥400 branch) — but only when the response is a 401 carrying at least one parseable `WWW-Authenticate` challenge (`parse_auth_challenges`, RFC 9110, `realm` only, malformed → no challenges → no pause). The query carries `InterceptPhase::Auth`, the parsed `auth_challenges`, and the 401's `InterceptResponse` payload (the actor needs the response fields for the event). The decision type is `InterceptDecision::ContinueWithAuth { credentials: Option<(String, String)> }`: `Some` re-issues the same request with an `Authorization: Basic` header via the existing `fetch_raw_with_headers` / `fetch_raw_with_headers_no_cache` client API, under the same network request id, and the retried response replaces `resp` wholesale (the record and the MIME gate see the final response, exactly once); `None` resumes with the 401 (covers both `default` and `cancel`, which §7.5.5.5 makes observably identical). The retry happens only when a Basic challenge is present — Digest-only resumes with the 401 (Tier 2, enforced in the engine, not just the dispatch layer) — and only once per consult, so a second 401 loads as a normal document (no retry flag; the consult simply never runs again for that response). A retry transport failure fails the navigation honestly with the same failed-recording as the original fetch error. The actor gains `TargetEvent::AuthPaused` (mirroring `ResponsePaused` + `challenges: Vec<(String, String)>`); the closure branches on `query.phase` and fails open to plain `Continue` when the payload or the challenges are missing. The BiDi `AuthPaused` arm (dispatch.rs) auto-continues when no intercept matches, else flushes the held `beforeRequestSent` FIRST (the driver creates the Request only from it), builds the blocked `network.authRequired` from the pause (`bidi_response` on a CDP-shaped JSON + `authChallenges` added post-hoc, since the helper drops unknown fields; `navigation` via `navigation_for`; `redirectCount` = the pause's final hop count), records pending with `InterceptPhase::Auth`, and sends regardless of subscription; no `response_started_blocked` marker (the record is post-decision on both paths, so exactly one `responseStarted` falls out). The CDP server auto-continues auth pauses immediately (no auth surface in CDP). The pump gains two fixes, both latent since M60: the live-send predicate is now `batch_has_blocked_event` (all three pause types — `beforeRequestSent`/`responseStarted`/`authRequired` — with `isBlocked`, Gate 0 test pins it; any future blocked event type must join it), and a live blocked batch now flushes what the pump deferred earlier FIRST, in order (otherwise `navigationStarted` arrives after the blocked event and Puppeteer never adopts the request — `page.goto()` resolves to null). `network.continueWithAuth` joins `is_network_decision` (else a paused navigate deadlocks). Battery 1121/1141/1121, stub 45, bidi 75, devtools 106, hashes M11 unchanged, fuzz 2000/2000, regressions 71/72 in the parent's run. See `docs/NETWORK_AUTH_BIDI_EVALUATION.md`.

### 3.68 POST request bodies + `network.getData` request arm (Milestone 65)

The request body travels the same path the response body already did, one
layer at a time. The client (`veyra-net`) gains method + body at
`FetchRequest` (`method: String`, default `"GET"`; `body:
Option<Vec<u8>>`, default `None` — dedup keys on the whole struct, so a
POST and a GET to the same URL fetch separately) and a trait method
`fetch_raw_with_method` (default impl delegates GET-without-body to the
old path; `fetch_many` routes non-GET / with-body entries through it).
`fetch_async` takes `method: &str, body: Option<&[u8]>`: it overrides
`use_cache = use_cache && is_get` (a POST never touches the cache —
lookup, revalidation headers, and the 2xx write all sit behind the one
override), enforces the 10 MB body cap at entry (`BodyTooLarge`, the
response cap reused), and builds the hyper request with the real method
and `Full::new(Bytes::copy_from_slice(body))`. Redirect hops resend the
SAME method + body (no 303→GET conversion — the record keeps the
original method and stays truthful; the conversion is a named
follow-up). The loader (`veyra-resource`) gains the same two fields on
`ResourceRequest` and threads them through `fetch_api` →
`fetch_raw_with_method` and through `fetch_many_with_hook` phase 1 into
the `FetchRequest`; all subresource call sites pass GET/`None`. The JS
binding (`veyra-js`) reads `init.body` (undefined/null → `None`; string
→ lossy UTF-8 bytes; non-string → `TypeError`), accepts GET/POST only,
and appends the fetch-spec default `text/plain;charset=UTF-8` when the
caller set no content-type (case-insensitive check, caller-set wins, no
duplicate). `FetchHook` gains a 4th parameter (`Option<&[u8]>`); the
engine hook passes method + body to `fetch_api` and records both in the
`NetworkFetchRecord`. The network log stores `method` + `request_body`
on `NetworkFetchRecord` (transport) and `NetworkRecord` (store);
`emit_chain` → `emit_started` carry them into the `RequestWillBeSent`
event (hop RWSs in `emit_rest` keep GET/0 — redirect-after-POST is a
follow-up); `NetworkLog::get_request_body` mirrors `get_response_body`
(unknown id → `UnknownRequest`; known → bytes + base64 flag, empty for
GETs); the actor mirrors the `GetResponseBody` trio
(`EngineCommand::GetRequestBody`, accessor, handler). The BiDi
`network.getData` request arm shares routing, shaping, and the error
contract with the response arm — only the accessor differs. The
per-session `request_methods: HashMap<String, (String, usize)>`
(`Session`, session.rs:101) is populated from every RWS conversion
(whether held or emitted) and read back by the
`ResponseReceived`/`LoadingFinished`/`LoadingFailed` conversions via
`request_method_and_size` (fallback `("GET", 0)`); entries drop on
completion, so the table is bounded by in-flight requests. The three
pause arms pass the table's body size (the pause query carries no
body). `bidi_request`/`bidi_before_request_sent` take a `body_size`
parameter, real on every event kind. No CDP change (`Network.
getRequestPostData` is a follow-up). Battery 1132/1152/1132, stub 45,
paint 38, bidi 78, devtools 106, hashes M11 unchanged, fuzz 2000/2000,
regressions 74/74 in the parent's run. See
`docs/NETWORK_POST_BIDI_EVALUATION.md`.

### 3.69 Form submission (Milestone 66)

Submission is split at the same boundary as M57 history: the runtime
builds the submission (it owns the input state, the checkedness, the
selection, and the DOM) and the engine performs the navigation. The
new module `crates/veyra-js/src/form.rs` holds the algorithm —
`urlencode` (space → `+`, `%02X` uppercase hex), `collect_form_data`
(successful controls in document order: named, not disabled,
checkbox/radio only when checked, select → each selected option,
submitter contributes `name=value`, file inputs contribute nothing),
and `build_submission` (target URL from `action` resolved against
the document URL, method normalisation, submitter overrides). State
is the prerequisite the milestone had to build first: `checked` on
`InputState` (default from the attribute) and a per-`<select>`
selected-option set (defaults from the `selected` attribute, else
the first non-disabled option). The click default action hooks into
`dispatch_event` / `dispatch_mouse_event` and the `click()` /
`dispatchEvent` bindings — not `dispatch_click`, which is a
one-liner over the generic event path — with each choke point
running the default action exactly once. The `submit` event fires
through the same walk with a pre-built event object carrying the
`submitter` own-property. The runtime queues a submit action
`(url, method, body)` in a queue beside the history queue, and
`after_js_for` drains it with a single take (not a loop: each
action navigates, and the new document's own scripts are drained
by that navigation's own `after_js`). The engine side is one new
entry, `Engine::navigate_with_body`, wrapping
`navigate_network_impl` with method + body parameters; the M50/M61/
M64 hook consults and the network records take the real method and
body length from it, so a POST navigation gets interception,
response-phase, and auth handling for free. The CDP actor extends
the M57 lifecycle-burst pattern to its mouse/touch/key arms:
snapshot loader + URL before dispatch, emit the navigation burst
on a loader change. BiDi needs no equivalent because its evaluate
paths already share the actor's broadcast channel.

### 3.70 BiDi input actions (Milestone 67)

Input over BiDi is a server-side translation layer, not an engine
feature: the new module `crates/veyra-bidi/src/input.rs` owns the
whole action model, and the engine's dispatch functions
(`dispatch_mouse_event` / `dispatch_touch_event` /
`dispatch_key_event`) are called exactly as the CDP actor calls
them — with `button`/`buttons`/`click_count` supplied by the
caller, because the engine tracks no button state and no click
count. The module splits into two phases: `extract_actions`
validates the entire call first (types, duplicate source ids,
missing x/y, button range, key value shape — malformed beats
unsupported, so wheel and element origin are refused only after
everything else checks out), and the tick executor walks
`0..max_len` across sources in call order, computing each tick
action's engine call from the live per-(session, context) state
(`Session.input_states`, keyed by context id, surviving
navigation, dying with the session). The state is the whole
reason the translation exists: the click-count rule (same button
+ same rounded position + within 500 ms), the buttons bitmask,
the held-modifier set in down order, the last pointer position
for `"pointer"`-origin moves, and the per-source touch point ids
all live there. Keys are derived from `value` alone (one PUA
table + US-layout derivation); the engine then keys off the
`key` NAME exactly as it does for CDP. `releaseActions` is the
inverse of the state machine: undo from state in reverse, then
drop it. The pump needs no change (normal commands, not
decisions), and the M66 navigation burst rides along because
the dispatch goes through the shared `EngineActor` commands.
Three engine gaps the gate exposed are fixed at the same
boundary the milestone already owned: the runtime's key path
now applies Shift to a single lowercase letter before building
the event init (the CDP path gets it for free); `IntersectionObserver`
is a new runtime module (`intersection.rs`) whose entries are
computed from the layout hook against the live viewport (the
initial entry is delivered synchronously inside `observe()` —
there is no observer task queue); and anchor activation is a
new `NavigateAction` queue drained by `after_js_for` beside
the history and submit queues (single take, plain same-tab GET).

### §3.71 — Digest authentication (M68)

Digest auth lives in a new `veyra-resource` module, `digest_auth.rs` (646 lines): `DigestAlgorithm` (Md5 / Md5Sess / Sha256 / Sha256Sess / Sha512_256 / Sha512_256Sess, case-insensitive parse, wire names `MD5` / `MD5-sess` / `SHA-256` / `SHA-256-sess` / `SHA-512-256` / `SHA-512-256-sess`), `DigestChallenge` (realm, nonce, opaque, algorithm, `algorithm_specified` — the header echoes `algorithm` iff the challenge specified one or the algorithm is not MD5 — qop list lowercased in order, stale, charset, userhash), `parse_digest_challenges` (challenge-list grouping over the shared `split_challenge_list` / `parse_challenge_params` helpers refactored out of `parse_auth_challenges`, which keeps its exact behavior — its 4 pinned tests pass unchanged), `digest_auth_header` (returns `None` for userhash / non-UTF-8 charset / auth-int-only qop; HA1 = H(user:realm:pass), `-sess` re-hashes HA1 with nonce + cnonce, HA2 = H(method:uri), qop response = H(HA1:nonce:00000001:cnonce:auth:HA2), no-qop = H(HA1:nonce:HA2), all lowercase hex via RustCrypto), `new_cnonce` (16 getrandom bytes, 32 lowercase hex), `request_target` (path + optional `?query`). The auth consult at both sites (document `navigate_network_impl`, subresource `fetch_many_with_hook` phase 3) now runs the M68 selection: first usable Digest challenge → Digest retry (fresh cnonce per attempt), else Basic, else resume 401; the retry re-issues the same method + body under the same network request id through `retry_navigation_with_auth` / `retry_subresource_with_auth` (POST keeps `application/x-www-form-urlencoded`; cache-disabled tabs use the new `HttpClient::fetch_raw_with_method_no_cache`, default delegating to `fetch_raw_with_method`, real impl passing `use_cache=false`); a bounded stale re-retry (retried 401 with `stale=true` and a different nonce → one fresh Digest header, one more fetch, no second driver consult, no downgrade) closes the loop. The driver never picks the scheme: `network.continueWithAuth` passes username/password through unchanged, and `authRequired` still carries only `{scheme, realm}` on the wire (full Digest params stay engine-internal). The CDP actor gains two helpers in `actor.rs`: `install_interception_hook` (the M50 hook extracted from `navigate_on_tab_with`, armed-only via the shared refcount set, fail-open on a closed decision channel) and `install_network_live_hook` (network-only live hook forwarding `Started` + `DocumentNetwork` + `NetworkEvents` when interception is armed, DCL deliberately left to the arm's post-call burst), both installed in the five arms whose engine calls can drain a navigation (Evaluate, CallFunctionOn, DispatchMouseEvent, DispatchTouchEvent, DispatchKeyEvent) and cleared on return, with `live_hooked` dedup skipping the arms' own `broadcast_navigation_started`. When interception is not armed, the arms behave exactly as before (no hooks, M57 post-call burst). The TestServer (`engine-api/tests/server.rs`) is now a real Digest verifier (own header parser, own response formula; the hash primitive is shared with the engine, the RFC-vector unit tests break the circularity from the other side) with routes `/basic-digest` (MD5 no-qop verifier), `/digest-sha256`, `/digest-stale` (stateless: valid for N1 → 401 `stale=true` + N2, valid for N2 → 200), `/digest-mixed` (Digest-only acceptance, proving the preference), `/digest-js` + `/digest-img`, `/auth-echo` (Basic-gated method+body echo). New gates: `puppeteer-network-digest-bidi.mjs` (node fixture server verifying every Digest `Authorization` with `node:crypto`, 9 steps, 41 assertions) + `raw-network-digest-bidi.mjs` (phases A–F, 67 OK lines). No new BiDi method (count stays 38).

### §3.72 — M69: values-maps audit harness (no behavior change)

`crates/veyra-style/src/audit.rs` adds a pure measurement layer beside the style engine: `StyleStats` (styled elements, values/customs entries, distinct customs maps, distinct styles by content hash, map capacity/buckets/slot/table bytes, heap counts, `values_bytes_accounting`, per-property classification, top-10 shared identities) plus `StyleMap::audit()`, `StyleStats::report()` (deterministic `key=value` lines), and `ALL_PROPS` (the 72 properties `compute_element` inserts, guarded against drift by `all_props_matches_compute`). The canonical identity hashes all 72 `values` entries (sorted by `PropertyId` debug name) plus the full `custom_properties` contents (sorted by name), so sharing one `Rc<ComputedStyle>` per identity would require the customs to match too. The live egress is an `#[ignore]`d integration test (`crates/veyra-engine-api/tests/m69_values_audit.rs`) — no production API, endpoint, or BiDi/CDP command was added, and no `ComputedStyle`, `compute_element`, `compute_map`, `values` representation, or `get()` call site changed. The audit's numbers (live Wikipedia: 9,172 styled, 660,384 entries, 441 distinct styles, 98.1 MB accounting) and its recommendation (option (a) hash-consing in `compute_map`, ≈93 MB) are recorded in `docs/VALUES_MAPS_AUDIT.md` §§2/6 and `docs/ENGINE_DECISIONS.md` §77; the fix itself is a later milestone, El's decision. The fixture in `audit.rs` (12 elements, 7 distinct styles) is the regression anchor the fix must keep, except for the deliberately-changed accounting field.

### §3.73 — M70: hash-consing in `compute_map` (style sharing)

`compute_map` (`crates/veyra-style/src/computed.rs`) now interns identical `ComputedStyle`s behind one `Rc` per distinct identity, in a per-pass local table that dies with the pass (no persistent table, no invalidation: `StyleEngine::compute` already caches the whole `StyleMap` and `map.clone()` is Rc clones). A hit is resolved by full content equality, never by the hash alone — a collision is correctness-neutral (worst case: one element stays unshared). The canonical identity (`style_identity`, moved from `audit.rs` to `computed.rs`) hashes all 72 `values` entries sorted by `PropertyId` declaration order plus the `custom_properties` contents sorted by name. The audit harness (`audit.rs`) keeps its logical fields with M69's definitions and adds stored fields (`stored_heap_values`/`stored_heap_bytes`/`stored_values_bytes_accounting`) so the saving is measured, not re-baselined. Sharing is safe by construction: the only mutation of a stored style anywhere is `set_style_length`, which uses `Rc::make_mut` (CoW), and no code relies on style-pointer uniqueness. Measured: stored values accounting 98.1 MB → 4.86 MB, distinct styles 441 unchanged, server steady-state RSS 175.3 → ~74 MB, release compute ~2× faster on a 2,005-element doc. See `docs/STYLE_SHARING_EVALUATION.md`.

### §3.74 — M71: modern-web probe (diagnostic scripts, no engine change)

`crates/veyra-devtools/tests/client/playwright-modern-probe.mjs` (CDP) and `crates/veyra-bidi/tests/client/puppeteer-modern-probe-bidi.mjs` (BiDi) are the first live-site probes: 11 targets, sequential, each spawning its own server (debug binary), 60 s goto / 30 s evaluate timeouts, one JSON line per site plus a 28-key API checklist evaluated on example.com (checklist runs only after navigating there first — evaluate on a never-navigated blank tab hangs, re-confirmed). The BiDi `load` step is a `readyState` poll (the property does not exist, so it always times out — that is the finding, not a script bug). The TodoMVC example step resolves the React link via `getAttribute('href')` + `new URL(attr, location.href)` because the `a.href` IDL property is undefined. Both scripts are now inside the regression glob, so a full regression run includes ~20 min of live-site time. See `docs/MODERN_WEB_PROBE_EVALUATION.md`.

## §3.75 — M72: per-phase navigation timing + goto bench

Navigation timing is now a first-class measurement. `NavigationTimings` (10 `Duration` fields) lives on the engine actor (`last_navigation_timings` / `nav_timing_accum`), armed per navigation, wrapping the real phases in `navigate_network_impl` — document fetch, parse, setup_js, js, subresource batch 1, style, preload join, images total, subresource batch 2 — and read back via `navigation_timings()`. Timers are `Instant` reads only when unarmed, accumulate only on the success return: zero behavior change to the navigation path. `veyra bench` gains `run_goto_bench`: wiki-scale (18,409 nodes, 9,205 styled), heavy-sub (20 imgs), heavy-js (500k loop) fixtures on a local TCP_NODELAY server, median of 7, release + debug; driver `goto-timing.mjs` (CDP) cross-checks the bench from the outside (goto→DCL ≈ engine total + ~2 ms CDP floor). Standing rules from this milestone: timing gates are release-profile gates (debug/release wiki goto 7.97×); the per-navigation JS-runtime teardown (M47 `force_collect()` in `setup_js_for`) is the dominant warm-goto cost and any fix must move it off the navigation path; the heavy-sub driver-vs-bench transport gap (~38–40 ms) is real and still undiscriminated (Nagle/delayed-ACK vs CDP event fan-out).

## §3.76 — M73: style-compute profiling harness

Permanent, cfg-gated measurement fixture for `StyleEngine::compute`
(`docs/STYLE_COMPUTE_EVALUATION.md` is the numbers; this section is
the mechanism). `crates/veyra-style/src/profile.rs` holds
`StyleProfile`: 10 timed buckets — (vii) inline parse, (i+ii) whole
`collect_matched_declarations`, (iii) `winning_declarations` +
winners partition, (iv) the 72-property `all_props` fill + `var()`,
(v-a) `style_identity` hash, (v-b) interning lookup/insert/equality,
(v-c) dropping the fresh style on an intern hit, (vi) customs,
(viii-a) the descendants walk, (viii-b) plumbing — plus counters
(elements, decls cloned, winners, intern hits/misses/collisions,
customs defined, inline present). Timers are per-element `Instant`
pairs accumulating into a thread-local; the bench reads the
accumulator after each full `compute_map` pass. Matching (i) is
split from clone/push (ii) by a bench-side replay of the same
compiled rules + index, not by per-rule timers in the hot path.

The feature is `style-profiling`, OFF by default: with it off the
module is empty and every call site is cfg-gated out, so the
shipped hot path is byte-identical to the uninstrumented build
(Gate 2 proves it: identical battery counts and M11 hashes). Run it
with `cargo test -p veyra-style --features style-profiling` (includes
the `profile_buckets_reconcile` test) or `cargo run --release -p
veyra-cli --features style-profiling -- bench` (prints the anchor
decomposition + the A/B/C/D scaling curve; median of 7, release
profile — timing gates are release-profile gates). Known results
(M73): the 72-property fill is the biggest single bucket (38.8%),
the M70 interning machinery is 42.8% in total (hash + equality +
fresh-drop on 9,196 hits), matching is ~29 ns/candidate and
second-order at real-page rule counts, and the cascade sort is
order-sensitive (driftsort) on mixed sheets.

## §3.77 — M74: winner-identity style sharing

`compute_element` is now two phases: Phase A `compute_winners`
(matching + cascade winners + customs partition, regular winners
sorted by `PropertyId`) and Phase B `build_style` (customs
resolution + the 72-property fill, unchanged). `compute_map`
keeps two per-pass tables: a winner-identity table keyed by the
hash of (regular winners, raw customs, parent winner identity)
with snapshot-equality resolution, and the M70 content table as
a second level on winner misses. A hit clones the stored
`Rc<ComputedStyle>` and the stored snapshot `Rc` and never
builds a style; a collision builds and content-shares without
overwriting the stored winner entry. Parent identity flows
through a parallel `by_ptr_snapshot` map (node ptr →
`Rc<WinnerSnapshot>`), so a child's identity includes the
parent's winner identity transitively. The profile harness
buckets (v-a)/(v-b)/(v-c) now mean winner-identity hash /
winner-table lookup + snapshot equality (+ content lookup on a
miss) / dropping the fresh winner vecs on a hit; the reconcile
test (sum ≤ wall) still holds, but the harness's own counter
overhead (~13 `RefCell` borrows/element outside timed
intervals) now dominates the remainder (78.5% reconcile at a
14.58 ms wall) — future profiling needs a lower-overhead
harness. The fill is paid only on winner misses now (11 of
9,205 elements on the wiki fixture), so the remaining style
costs are matching + winners (cascade sort, order-sensitive)
and the harness itself.

## §3.78 — M75: single-pass winner selection

`winning_declarations` (`crates/veyra-style/src/cascade.rs`) no longer
sorts. One pass over the matched-declaration stream keeps the best
declaration per property in a 79-slot array indexed by
`PropertyId::slot()` (`properties.rs:223`, `KNOWN_SLOT_COUNT = 79`);
`Custom`/`Unknown` properties have no slot and are deduped in a small
side list by property equality. The comparison is `cascade_beats`
(`cascade.rs:131`): the tuple `(rank, specificity, order)` with `>=`,
so a full tie keeps the later stream position — exactly the old
stable-sort + last-wins semantics. Winners leave the input vector by
descending `swap_remove` (stack buffer of ≤ 128 indices, sorted
descending; a keep-mask fallback covers pathological custom counts).
`compute_winners` (`computed.rs:326`) is unchanged: it still receives
one winner per property and partitions into `regular` (sorted by
`PropertyId`) + `raw_custom`. The winners bucket (iii) timer is
unchanged; the M73/M74 bench measures the result. `cascade_sort` is
deleted; nothing else calls it.

## §3.79 — M76: the fill cost decomposition (measured, no code change)

`build_style` (`crates/veyra-style/src/computed.rs:385`) builds the
full 72-entry `ComputedStyle.values` map on every winner-identity
miss. The M76 breakdown (temporary cfg-gated 3-pass timers, removed
before shipping) decomposes the per-build cost at B-2017 as:
find (`regular.iter().find()` + winner clone, 72×/build) 0.76 ms,
resolve (var()/Inherit/Initial/Unset + `initial_value()` + parent
lookups) 4.03 ms, insert (72 `values.insert` into the pre-sized
FxHashMap) 2.43 ms. The fill is allocation-shaped: ~59 of the 72
properties take `initial_value()` per build and ~57 of those
allocate a fresh `CssValue` (`Keyword(String)` on most arms).
The winner slice is small (~4 entries at B-2017), so indexing it
cannot move the gate — the (a) slot-indexed variant and the static
initial-value table are closed (measured ceilings, §3 of the eval).
Any future fill work is one of the two redesigns: lazy fill (no
72-entry map per miss; fill on read) or `CssValue` interning
(share resolved values instead of allocating per build). Neither
is implemented; both need their own plan.

## §3.80 — M77: the profiling harness accumulates into locals (measured no-win)

The style-profiling harness (`crates/veyra-style/src/profile.rs`,
M73) now accumulates per-element timings into a plain
per-pass `LocalProfile` (a `StyleProfile` alias, no TLS)
threaded as a cfg-gated `&mut` parameter through
`compute_map` → `compute_winners` → `build_style`, and
flushes it once into the thread-local at the end of
`compute_map` (`flush_local`). The 22 `add_*` fns are gone.
Measured effect: none within noise (wall −0.26 ms,
remainder unchanged) — the thread-local accesses were
~0.26 ms total, not the ~4–5 ms hypothesised. The harness
is kept as a simplification; the remainder is dominated
by the untimed `Instant::now()` start-calls (~3.7 ms at
the anchor) plus scaffolding (~1.5 ms). With the feature
off the module compiles to nothing and the shipped hot
path is unchanged.

## §3.81 — M78: the style sharing cache (LRU 32)

`StyleEngine` now carries a `SharingCache`
(`crates/veyra-style/src/computed.rs`): an `FxHashMap` from a
64-bit sharing key to `(Rc<ComputedStyle>, Rc<WinnerSnapshot>)`
plus a `VecDeque` LRU order, capacity 32. The key is computed
before matching from the parent's key (a hash chain over the
full ancestor path, which covers descendant/child combinators),
the element's tag, all attributes (canonical order), the raw
inline `style` string, and — only when the compiled stylesheet
observes them, per a sensitivity mask scanned in
`ensure_compiled` — sibling index/total, type index/total, a
rolling hash over preceding element siblings, and whether the
element has non-comment children (`:empty`). On a hit both
maps are populated and matching + cascade + winner hashing +
fill are skipped; on a miss the element is computed normally
and inserted under its own key on every resolution. The cache
is cleared whenever the compiled rules are rebuilt, so no
stale style can be served. `compute_node` (bench/test-only)
opts out, keeping the anchor walls and the reconcile test
cold-comparable.

## §3.82 — M80: `document.readyState` + `a.href`

`ReadyState` (`Loading` / `Interactive` / `Complete`) is a field on
`HostState` (`crates/veyra-js/src/runtime.rs:815,841`), exposed by
a read-only accessor on the `Document` prototype
(`bindings.rs:3268`) and driven by the engine through
`BoaRuntime::set_ready_state` (`runtime.rs:1209`): fresh runtimes
start `Loading`, `fire_dom_content_loaded` flips to `Interactive`
(`lib.rs:2857`), load completion flips to `Complete`
(`lib.rs:3045` local-scheme path, `:4256` end of `load_html_impl`).
`a.href` is `install_anchor_members` (`bindings.rs:2032`), wired
into `build_html_tag_proto` at `:1902` alongside the M54 image and
M80 anchor members: no attribute → `""`, otherwise resolved by
`resolve_url_input` against the document URL, unresolvable → the
raw attribute, setter → `set_attribute` + `mark_mutated` only.
Gate scripts `cdp-readystate.mjs` / `puppeteer-readystate-bidi.mjs`
(12 assertions each, local fixture) and new tests
`veyra-js/tests/readystate_anchor.rs` (10) +
`veyra-engine-api/tests/readystate.rs` (4). The BiDi probe re-run
flips 11/11 `load` FAIL (M71) to 11/11 PASS.

## §3.83 — M81: `XMLHttpRequest` (async, Tier 1)

New module `crates/veyra-js/src/xhr_bindings.rs` (~1,100 lines):
`XhrState` / `XhrData` per instance (`Rc<RefCell<...>>`),
constructor + prototype (`open` / `send` / `abort` /
`setRequestHeader` / `getResponseHeader` / `getAllResponseHeaders` /
`addEventListener` / `removeEventListener` / `dispatchEvent`),
accessors, `on*` handlers, and the delivery job
(`schedule_xhr_delivery` → `deliver_xhr_outcome`, one `GenericJob`,
generation-counted). XHR is a real `EventTarget` on a non-node:
`EventState` gained `target_xhr_id` / `current_target_xhr_id`
(`bindings.rs`); the object lives under `__xhr_<id>` in
`__veyra_refs` (the `__mo_<id>` pattern). `send()` runs the
`FetchHook` inline and captures the outcome; transitions 2 → 3 → 4
+ events fire on `drain_jobs`. String bodies only, `responseType`
`""` / `"text"` only, `upload` undefined, `timeout`
stored-not-enforced, `withCredentials` stored, no forbidden-header
filtering, `getAllResponseHeaders` in hook order, 404 = `load`
(M39), cross-origin = error path (same-origin only). Tests
`veyra-js/tests/xhr.rs` (19); gates `cdp-xhr.mjs` /
`puppeteer-xhr-bidi.mjs` (45 assertions each). The BiDi probe
checklist flips `typeof XMLHttpRequest` to `"function"`;
`WebSocket` still `ReferenceError` (M82).

## §3.84 — M82: `WebSocket` (async, Tier 1)

New modules: `crates/veyra-net/src/ws_client.rs` (610 lines,
`tokio-tungstenite 0.28`, `spawn_ws`, `run_connected` select
loop — text → `WsInbound::Text`, binary → `WsInbound::Binary`,
close frame → `Closed` after flushing tungstenite's automatic
close reply, bare TCP close → code 1006 not clean, stream
error → `Failed`; pings answered inside tungstenite's
`read()`) and `crates/veyra-js/src/ws_bindings.rs` (1,039
lines): `WsData` / `WsState` per instance
(`Rc<RefCell<...>>`), constructor + prototype (`send` /
`close` / `addEventListener` / `removeEventListener` /
`dispatchEvent`), accessors, `on*` handlers, and the delivery
job (`schedule_ws_delivery`, one `GenericJob`). `EventState`
gained `target_ws_id` / `current_target_ws_id`
(`bindings.rs`); the object lives under `__ws_<id>` in
`__veyra_refs` (the `__xhr_<id>` pattern); `HostState::ws_poll`
holds `Weak` handles to live instances only (pruned on each
poll), with one poll call in `BoaRuntime::tick`. `veyra-net`
is an optional dependency of `veyra-js` (gated behind the
`js` feature); the `WsOutboundSender` alias keeps `veyra-js`
from naming `tokio`. Tests `veyra-js/tests/websocket.rs` (9)
+ `veyra-net` `ws_client` (4); gates `cdp-websocket.mjs` /
`puppeteer-websocket-bidi.mjs` (48 assertions each). The
`ws` 8.22.1 echo server is reused from the BiDi client
`node_modules` via a symlink in the CDP client dir. The probe
checklist flips `typeof WebSocket` to `"function"`;
`crypto` / `FormData` / `Blob` / `AbortController` /
`URLSearchParams` still absent (M83/M84).

## §3.85 — M83: `FormData` / `Blob` / `URLSearchParams` / `AbortController` / `FileReader` (Tier 1)

New modules in `crates/veyra-js/src/`: `url_search_params.rs`
(710 lines: `URLSearchParams` ctor/proto/iterators +
`URL.searchParams` live accessor + 3 pure-Rust `parse_query`
tests), `blob_bindings.rs` (360 lines: `Blob` ctor/proto +
shared-bytes `BlobData` + `make_array_buffer` + 1 pure-Rust
`sanitize_blob_type` test), `form_data.rs` (604 lines:
`FormData` ctor/proto/iterators + multipart encoder + 3
pure-Rust `encode_multipart` tests), `abort_bindings.rs`
(618 lines: `AbortController` / `AbortSignal` +
`abort_error` + `signal_reason`), `file_reader_bindings.rs`
(690 lines: `FileReader` ctor/proto + delivery jobs +
hand-rolled base64), and `shared_body.rs` (153 lines, El's
follow-up refactor: `extract_request_body` +
`apply_default_content_type`, called by both `fetch()` and
XHR `send()`; 4 pure-Rust CT-helper tests). `bindings.rs`
(7,552 lines) keeps orchestration only; `xhr_bindings.rs`
(1,303 lines) gained body dispatch + `responseType`
`"blob"` / `"arraybuffer"`. `EventState` gained
`target_abort_signal_id` / `current_target_abort_signal_id`
+ FileReader equivalents (`runtime.rs`); objects live under
`__abort_signal_<id>` / `__filereader_<id>` /
`__params_<id>` in `__veyra_refs` (the `__xhr_<id>` /
`__ws_<id>` pattern). `get_from_refs` returns
`Some(undefined)` for a missing key — call sites must test
`is_undefined()` explicitly, never `.unwrap_or(...)`
(two M83 bugs caught by Gate 1, not the unit tests).
`URL.createObjectURL` is absent (needs a blob registry +
`blob:` scheme — separate milestone, see the 2026-11-14
research note). The M71 checklist now flips the five to
`"function"`; `crypto` is still absent (M84).

## §3.86 — M84: Web Crypto API (`crypto.getRandomValues` / `randomUUID` / `subtle.digest`)

One module, `crypto_bindings.rs` (462 lines): `crypto` is a plain object
(not constructible), installed always (fixed surface). `getRandomValues`
is a plain method; `randomUUID` and `subtle` are getters reading the live
per-tab `HostState::document_url` per access — secure iff `https` or
loopback host (`localhost`, `127.0.0.1`, `[::1]`), per the pure-Rust
`is_secure_context` helper (port/userinfo stripped, host lowercased,
IPv6 bracket handled; empty / `about:` / `file:` / `data:` / unparseable →
NOT secure). Non-secure → both getters return `undefined`. The subtle
object (`digest` only — `generateKey` etc. honestly absent) and the uuid
function are stored in `__veyra_refs` (`__crypto_subtle`,
`__crypto_random_uuid`) so the getters are same-object. The fill path:
`getrandom::fill` → `JsArrayBuffer::from_byte_block` → per-kind
`from_array_buffer` → `target.set_values(view, Some(0))`; `byteLength >
65536` → `QuotaExceededError`, float TypedArrays / `DataView` →
`TypeMismatchError`. `randomUUID` formats 16 OS-random bytes manually
(version nibble `0100`, variant bits `10`, lowercase hex `8-4-4-4-12`) —
`uuid` is not in the lock. `subtle.digest` (SHA-1/256/384/512) reuses the
M83 shared BufferSource readers and settles through ONE `GenericJob`
(`drain_jobs`); unknown algorithm → `NotSupportedError` rejection. Errors
are real named `Error` objects via `throw_named` (`BoaError::from_opaque`).
Install order: crypto after `file_reader`, before `xhr` (locked-order
comment updated). No `OnceLock`, no statics. `getrandom`/`sha2`/`sha1`
added as direct `veyra-js` deps (already locked/cached, resolved offline).

## §3.87 — M85: Canvas 2d Tier 1 (`HTMLCanvasElement` + `CanvasRenderingContext2D`)

Two new modules: `veyra-paint/src/canvas.rs` (`CanvasSurface`, 536 lines)
and `veyra-js/src/canvas_bindings.rs` (603 lines). The surface owns a
`tiny_skia::Pixmap` (`Option` — `None` at 0-size), a CTM `SkTransform`,
fill/stroke `PaintColor`, a path as `Vec<PathSeg>` (rebuilt into a
tiny-skia `Path` on each fill/stroke, so one path can be filled then
stroked), and a saved-state stack (transform + fill + stroke, NOT path).
`ctm.pre_concat(m)` is the canvas post-multiply (tiny-skia `concat(a, b)`
= a∘b); `from_rotate` takes DEGREES, so `rotate(radians)` converts via
`to_degrees()`. Per-tab state: `HostState::canvas_surfaces`
(`HashMap<usize, CanvasSurface>`, node-ptr key) + `canvas_bitmaps_dirty`;
`take_canvas_bitmaps()` returns `Some` only when dirty (clearing the
flag), `canvas_bitmaps_snapshot()` returns the live map regardless.
The engine installs the map into `PaintEngine::set_canvas_bitmaps`
(whole-map replace) from `after_js_for` (active tab only) and
`Engine::paint()` (tab-change re-sync — bare tab switches go through NO
engine hook); navigation and `clear_data` clear the map. `BuilderCtx`
carries `canvas_bitmaps` through both display-list builders; `paint_box`
emits `DisplayItem::Image { rect: bb, image, repeat: false }` for a
canvas with an entry. The §0.7 fix: both install sites also call
`mark_paint_dirty()` — paint-dirty alone leaves the compositor
rasterizing the old list. Layout: `is_canvas_element()` in `veyra-dom`;
attr width/height win, else 300×150; height preserves the bitmap ratio
under CSS-constrained width like `<img>`; the height ATTRIBUTE beats
the ratio. UA sheet: `img, canvas { display: inline-block; }`. Binding:
`install_canvas_members` on the canvas proto; `width`/`height` IDL
accessors (finite + 0..=2_147_483_647 → floor → set attribute; else
ignore); `getContext('2d')` same-object via `__canvas_ctx_<ptr>` refs
(the `get_from_refs` trap is handled with an explicit
`!existing.is_undefined()` check); `webgl`/`webgl2`/unknown → `null`;
`getImageData` returns a plain object `{width, height, data:
Uint8ClampedArray}` (crypto's `AlignedVec` + `from_byte_block` +
`from_array_buffer` pattern); zero or negative w/h → `IndexSizeError`
(named `Error`, M84 convention); `toDataURL` always PNG via `encode_png`
+ the hand-rolled `base64_encode` (now `pub(crate)`). Pixel cap 2^24 →
`RangeError`. No `OnceLock`, no statics.

## §3.88 — M86: SVG `document.createElementNS` (DOM-level Tier 1)

`Namespace` (`veyra-dom/src/node.rs:56-62`) is now
`Html | Svg | MathMl | Other(String) | None` — hence no longer
`Copy` (the `Other` URI is a heap string; three `ns.clone()`
sites in `tree_builder.rs`). `from_uri(Option<&str>) ->
Option<Namespace>` maps null/"" to the DOM null namespace,
the three known URIs to their variants, anything else to
`Other`. `Node::namespace()` maps the `None` variant back to
Rust `None`, so every caller sees the DOM null. `prototype_for`
(`bindings.rs:972-1010`) dispatches on namespace first: `Svg`
→ the shared `SVGElement` prototype (stored in refs under
`__SVGElement_proto` since M86; abstract constructor, chain
`SVGElement` → `Element.prototype`); `MathMl` / `Other` /
null → the plain `Element` prototype; `Html` → the per-tag
table, looked up by the case-preserved LOCAL name
(`split_qualified_name(tag).1`). `createElementNS` sits next
to `createElement` (`bindings.rs:3403`): nullable namespace
arg checked with `is_null()`/`is_undefined()` before
`arg_string` (which would coerce `null` to `"null"`), the
qualified name stored verbatim (no lowercasing), validation
in `veyra-dom/src/names.rs` (DOM Standard §1.4 "validate and
extract", steps 1-5 for the element context), errors as named
`Error` objects via module-local `throw_named` (third copy in
the codebase: crypto + canvas + bindings). `tagName`/`nodeName`
uppercase iff `namespace() == Some(Namespace::Html)`.
`localName`/`prefix` are derived by splitting the stored
qualified name on the first `:`. No layout/paint/style
involvement; no per-tag SVG constructors; no `MathMLElement`
global. The BiDi `script.callFunction` object-argument gap
(`page.evaluate(fn, {...})` → protocol error, CDP accepts it)
is pre-existing and NOT an SVG gap — the gates inline the
namespace URIs as literals to work around it.

## §3.89 — M87: `calc()` + `CSS.supports` (Tier 1)

`calc()` is evaluated by one pure-Rust module,
`veyra-css/src/calc.rs` (recursive-descent,
`+`/`-`/`*`/`/` precedence, nested `calc()` and
parenthesised groups), shared by validation
(`calc_type`, via `is_length_or_pct` in
`properties.rs`) and layout (`eval_calc`, via one arm
in `resolve_length` in `veyra-layout/src/lengths.rs` —
the only place a `%` gets its base, so `calc(100% -
20px)` resolves at layout time; `font-size` calc comes
free through `resolve_font_size`). `border_width_value`
accepts calc only when its type is pure `<length>`.
`to_css` space-joins calc args; every other function
keeps the `", "` join.

The parser already produced the calc shape
(`Function("calc", [Percentage(100), Keyword("-"),
Length(20, Px)])`) — but it swallowed parens, so
`calc((10px + 5px) * 2)` parsed as `calc(10px + 5px *
2)`. M87 adds `CssValue::Group(Vec<CssValue>)` (a
simple block), with arms in `feed_value` (tag 14 in
the style-sharing cache key), `resolve_var` in both
copies, `audit.rs` (`heap_of_value`), and `to_css`.
`CSS.supports` is a fresh-per-runtime plain object
(`veyra-js/src/css_bindings.rs`, `install_css` after
crypto, before xhr): two-arg
(property, value) via `PropertyId::from_name` +
`CssValue::parse` + `validate_value`, and one-arg
`"(prop: value)"` for exactly one parenthesised
declaration. No `CSS.escape`, no `@supports` at-rules,
no `min()`/`max()`/`clamp()`, no calc in grid track
sizing (`parse_track` still matches `CssValue::Length`
directly — a calc track is now validated but silently
skipped by `parse_track_list`, siblings kept; the arm
is Tier 2), no calc in `flex-basis` shorthand, no
calc in colors, no full `supports()` condition
grammar. No statics, no `OnceLock`.
## §3.90 — M88: Scrolling (Tier 1)

Two scroll mechanisms. Container scroll: the pre-existing
machinery (`compute_overflow` in `veyra-layout`, scroll layers in
`veyra-compositor/src/layer.rs`, `ScrollState` clamp, `set_scroll`
damages the clip rect — re-composite only). Document scroll: the
offset lives in the Compositor (`doc_offset`/`doc_max`,
`LayoutPoint`); the root layer carries a `doc_offset` field (set
only on the root by `Compositor::set_document_scroll`); the root
raster stays viewport-sized and is re-rendered windowed
(`rasterize_layer` translates top-level own items by
−(bounds.origin + doc_offset), (0,0) to children); the backend
propagates the offset to children at blit time
(`blit_layer` recurses with `eff_transform * T(-layer.doc_offset)`).
Non-scroll child layers clamp to the shifted `(doc_offset,
viewport)` window in `build_layers`, so a document scroll rebuilds
layers + re-rasterizes the visible ones (container scrolls are
unaffected). JS surface in `veyra-js/src/scroll_bindings.rs`
(`install_scroll`, after `css`, before `xhr`): `window.scrollTo`/
`scrollBy`/`scroll`, `Element.scrollTo`/`scrollBy`/`scroll`/
`scrollIntoView` (block/inline start|center|end|nearest, `behavior`
accepted and ignored — instant only), `scrollTop`/`scrollLeft`
(clamped get/set), `scrollHeight`/`scrollWidth` (= overflow size),
`document.scrollingElement` (returns `documentElement`),
`scrollX`/`scrollY`/`pageXOffset`/`pageYOffset`. State in
`HostState.scroll_maps` (`ScrollMaps`: per-node `ScrollInfo`,
adjust map, `doc_offset`/`doc_max` Cells, dirty lists; plain f32
data, no JS values, no `OnceLock`); one clamp + one walk in
`apply_scroll`/`apply_document_scroll`, shared by the `ScrollHook`
closure and the Engine; offsets survive layout rebuilds
(`refresh_scroll_info` preserves them, `ensure_compositor`
re-applies after `set_content`). Rects move: the adjust map
(cumulative ancestor container offsets, maintained incrementally
on scroll and recomputed at layout refresh) + the document offset
are subtracted in the layout hook, the hit-test hook, and
`dom_geometry`. `scroll_into_view_offsets` (pure, in
`veyra-js/src/scroll.rs`) is the one math shared by the JS binding
and CDP `dom_scroll_into_view` (nearest/nearest). Drivers: CDP
`Input.dispatchMouseEvent` `mouseWheel` is real (new
`EngineCommand::WheelScroll` → `Engine::wheel_scroll`, which
hit-tests, walks UP via parent pointers to the first scrollable
ancestor, else the document); BiDi `input.performActions` wheel is
real for viewport/pointer origins (element origin still refused,
same message pattern as `pointerMove`); `Page.getLayoutMetrics`
reports `metrics.scroll` in all four viewport fields; CDP
`DOM.scrollIntoViewIfNeeded` is real (exact detached-node error
strings kept). `SoftwareBackend::composite` fills opaque white
before blitting (canvas default; fixes the scrolled-frame
transparency gap). No `scroll` events, no smooth scrolling, no
scrollbars/snapping, no `DOMException`.

## §3.91 — M89: TodoMVC diagnosis (no new surface, no engine change)

M89: TodoMVC diagnosis (no new surface, no engine change)

The React TodoMVC example does not mount because `Element.style` does not
exist: React 19.2.5 reads `document.createElement("div").style` at module
top level, gets `undefined`, and `"animation" in undefined` throws during
bundle evaluation. The throw is recorded only in
`Engine::script_errors()`; neither driver surfaces it (H2 proven). Two
permanent engine tests in `crates/veyra-engine-api/tests/todomvc.rs`:
external-defer ordering (`"inline,defer"`, no script/resource errors) and
the timer-throw seam (`tick_js` fires, exactly one `script_errors` entry).
The two diagnostic scripts (`diag-todomvc-cdp.mjs`,
`diag-todomvc-bidi.mjs`) stay diagnostic-only — they exit 0 regardless of
verdict, so they deliberately carry no `cdp-`/`puppeteer-` glob prefix and
never join the regression suite. Follow-ups: `Element.style` milestone;
exception surfacing via the `script_errors()` seam.

## §3.92 — M90: teardown deferral (measured no-win; no architecture change)

No architecture change ships: the tree was reverted to the M89
baseline in full. What the milestone leaves behind is a corrected
record, not code. The deferral mechanism — an engine-side
`pending_js_collects` counter with `flush_pending_collect()` called
from the actor idle branch (the M32 timer-pump branch, shared by CDP
and BiDi through `EngineActor::start`) — was built, measured, and
reverted: it amortizes the bench collect almost ideally (mean
~26.5 ms/nav at N=2, ~13.3 ms at N=4) because the collect cost is
~flat in the number of dead realms, but the server never pays that
cost in the first place (~1–2 ms per collect on a fresh heap). Two
standing facts for future work: (1) the bench process accumulates
dead heap across sections on one thread, so bench collect numbers do
not transfer to the server — any future bench-vs-server comparison
must re-baseline in a fresh process; (2) neither automation server
sets `TCP_NODELAY` on accepted sockets (CDP `handle_stream`,
BiDi `run_connection`), while the bench servers and the HyperClient
do — the one-line fix is verified (−80% tight-loop goto on CDP) but
unshipped, awaiting El's call. The diagnostic `diag-warm-goto.mjs`
(same page/tab re-gotos, tight vs 50 ms-idle) stays diagnostic-only
under the `diag-*` prefix.

## §3.93 — M91: both automation servers set `TCP_NODELAY` (the M90 §3.92 note is closed)

The M90 §3.92 note — neither automation server sets `TCP_NODELAY`
on accepted sockets — is now closed: both do. CDP sets it at the
top of `handle_stream`; BiDi at the top of `run_connection`, the
single entry point for every accepted stream (the accept arm hands
the raw stream straight to it), before `accept_async`. One line per
server, Result ignored, same convention as the bench servers and
the HyperClient. The tight-loop goto drops from ~50 ms to ~15 ms
(CDP) / ~20 ms (BiDi) in the parent's session — the ~40 ms was
Nagle/delayed-ACK on the automation WebSocket, not engine time.
No architecture change beyond the socket option: no new actor, no
protocol change, no change to the event pump or the deferred-flush
ordering (M60). The one behavioural consequence worth recording is
a test-side one, not an engine-side one: with the ~40 ms delivery
delay gone, events generated near a phase boundary can now land in
the next phase's counting window — `raw-network-response-bidi`
Phase D's count excludes the Phase C `/plain` straggler for exactly
this reason (§7.3 of the M91 eval). Any future gate that slices
events by a captured index must reckon with prompt delivery; the
old counts were only stable because Nagle made delivery slow.

## §3.94 — M92: style values are `Rc`-shared; one initial value per property per pass

`ComputedStyle.values` is `FxHashMap<PropertyId, Rc<CssValue>>`
instead of `FxHashMap<PropertyId, CssValue>`. The `get()` /
`get_str()` accessors deref to `Option<&CssValue>`, so the 78
call sites are untouched and the sharing is invisible to readers.
Per pass, one `InitialCache` (79 slots indexed by
`PropertyId::slot()`) computes each property's `initial_value()`
at most once; every style that needs it afterwards takes an `Rc`
clone. The cache is created fresh per pass and dies with it —
there is no process-wide table and no `OnceLock` anywhere in the
style path, so no cross-tab sharing question arises (values are
immutable). Per-property resolution lives in `resolve_prop`; the
winner is now borrowed from the `regular` map instead of
find-cloned, inherited values are `Rc::clone`s, and a resolved
winner is wrapped in exactly one `Rc`. The one production
mutation site outside the fill loop, `set_style_length` (margin
collapsing), inserts `Rc::new(Length(..))`.

Effect, measured: the B-2017 `all_props` bucket drops 6.41 ms →
4.18 ms median (-34.8%); `resolve` drops ~4.03 → ~1.0 ms. The
insert bucket (~2.4 ms) is now the whole remaining fill. The M78
sharing cache is unaffected — `sharing_key` never reads `values`.
The audit's `stored_heap_bytes` now dedups by `Rc` pointer, so
the stored-accounting anchor moves 4,855,935 → 4,762,223 B; that
is an accounting-method change, not a behaviour change, and the
differential assertions are unchanged. Lazy fill (option (b)) was
NOT built: both `build_style` call sites flow immediately into
`content_share`, which hashes the full map, so filling lazily
would fill on every build anyway — see ENGINE_DECISIONS §99.

## §3.95 — M93: the style-profile harness counts what the code actually pays; reconcile 96%

Harness-only milestone — no engine architecture changes. The
bench's overhead formula now counts chained reads instead of
phantom timer pairs: at the anchor, 82,869 reads / 4.23 ms
instead of the old formula's 92,050 pairs / 9.39 ms, and the
M74–M77 corrected-wall series is restated ~1.8 ms higher. The
reconcile gap is closed by threading one `Instant` chain per
element through `compute_winners` / `build_style` /
`compute_map` (cfg-gated behind `style-profiling`; feature-off
is the old code exactly): each stamp closes one bucket and
opens the next, so clock cost lands inside buckets, and the
buckets reconcile **96.0%** (parent) against the ≥90% bar.
Fewer pairs was a measured no-win (deleting a timer moves its
bucket's work into the remainder) and a cheaper clock was
measured and dropped (COARSE ticks at ~1 ms, TSC projects
~87.6% on an unproven rate). `goto-timing.mjs` now exits on
its own. The corrected wall is exact regardless of where clock
calls land, because it subtracts the total clock cost — see
ENGINE_DECISIONS §100. No COMPATIBILITY clause: no behaviour
change.

## §3.96 — M94: selective sheet retain across tabs; retention explained, not leaked

The sheet/script memo is keyed per context and shared by all tabs in that context — the root of the tab-A bug. On navigation, `load_subresources` now computes a keep-set before the wipe: the sheet/script URLs referenced by other live tabs' documents in the same context, unioned with the new document's own requests, and retains only those in both memos (`CappedMap::retain`). A batch-1 fetch error evicts the URL unless another tab still needs it, so a 404 hook un-applies on re-navigation. Context disposal still drops the whole map. The second-load retention (+16.2 MiB) is explained, not a leak: history HTML grows +1.1 MB/nav up to the 20-entry cap, and the rest is allocator-held freed pages (a trim threshold drops it to 5.4 MiB). The corrupt PNG fixture is replaced and the old bench-formula line is deleted. COMPATIBILITY.md gains a "Since M94" clause in the CSS row for the sheet-retention fix.

## §3.97 — M95: `Element.style` as a live Proxy; React bundle evaluates, mount stalls elsewhere

`Element.prototype.style` is a `JsProxy` (six traps, M49 precedent) whose trap data is the shared `HostState` + the element's `NodeRef`; every trap re-reads the element's `style` attribute through `parse_inline_style` / `CssStyleDeclaration`, so the object is live and works on detached elements with no layout engine or document involved. The property universe is `PropertyId::all_known()` (79, slot order); the `has` trap additionally answers `true` for the six React vendor names and for names present in the element's own declarations. Mutations serialize through `set_attribute("style", …)` and reuse the existing invalidation path (`mark_mutated` → `note_dom_mutation` → style/layout/paint dirty) plus an Attributes mutation record, so a style write re-styles and re-lays-out like any attribute write. Values are validated semantically (`expand_shorthand` + `validate_value`); invalid values are silent no-ops and never write a half-parsed attribute. COMPATIBILITY.md gains a "Since M95" clause in the CSS row. The M89 TypeError is gone (the React 19.2.5 bundle evaluates cleanly), but TodoMVC still does not mount: the HostRoot holds pending lanes with a null child, so the concurrent render never commits — a separate investigation, not an `Element.style` gap.

## §3.98 — M96: `script_errors()` surfaced as BiDi `log.entryAdded` and CDP `Runtime.exceptionThrown`

A script error is now recorded where it is returned: every JS-throw return path in the js build pushes the `JsError` to `errors_staging` (drained to `script_errors` per call), and the executor's Classic arm no longer records separately, so a load-time throw is recorded exactly once. The actor diffs new errors against a per-tab delivered watermark in the engine thread (not a per-command `before`, which cannot see errors a timer records during the idle tick between commands) and is recreation-aware (a successful navigation always recreates the runtime; evaluate/callFunction use the M57 loader-id check), so a new document's errors are never lost when the counts happen to match. BiDi emits one `log.entryAdded` per new error (`type: "javascript"`, `level: "error"`, `text` = the message, same realm/context source and `epoch_ms()` timestamp as the console events, same subscription gating, no `stackTrace`, no `exceptionDetails`) at all six console sites; CDP emits one `Runtime.exceptionThrown` per new error (reused `js_error_to_exception_details` with the process-wide `NEXT_EXCEPTION_ID`, `exception_url` resolving the throwing script's URL or the document URL, `epoch_now()` seconds timestamp) at all six console sites, delivered to the issuing session exactly like `consoleAPICalled`. COMPATIBILITY.md gains a "Since M96" clause in the CDP row and the BiDi row. The M89 H2 (errors invisible to drivers) is closed on CDP by the diag flip and on BiDi by the gate + race probe; the React mount stall itself is unchanged.

## §3.99 — M97: gate pin is puppeteer-core 25.18.1; BiDi gates red on missing `navigationCommitted`

No engine code changed in M97 — the milestone is a test-client pin upgrade plus two gate assertions, and it surfaced a real missing BiDi event. Puppeteer 25.18.1's `Frame.#waitForNavigation` waits for `browsingContext.navigationCommitted` before the load wait; Veyra never emits that event (zero matches in `veyra-bidi`), so every Puppeteer navigation over BiDi hangs to the timeout while `evaluate`, raw-WS BiDi, and CDP all still work. The two new assertions — `page.reload()` with an already-aborted signal (25.18.1's `throwIfAborted` in `reload`) and cookie `expiry` persistence (25.18.1 floors the float to an integer before sending; Veyra reads it with `Value::as_u64`, so a float used to fall to a session cookie) — are proven discriminators on the old pin and wait for the follow-up. The follow-up is to emit `browsingContext.navigationCommitted` with `{context, navigation: <loader id>, url}` at commit time, next to the `navigationStarted` emission (dispatch.rs:2987), where the loader id already exists. ARCHITECTURE.md's current-state pin mention (§3.26 Tests line) moves 25.16.0 → 25.18.1; the historical-era 25.16.0 mentions elsewhere stay as written. COMPATIBILITY.md gains a "Since M97" clause in the BiDi row. The pin stays at 25.18.1 with the 25.16.0 tree backed up until the follow-up's gates pass.

## §3.100 — M98: `browsingContext.navigationCommitted` is emitted; BiDi gates green on puppeteer-core 25.18.1

The navigation family is now complete on the BiDi side: `navigationStarted` (requested url, at navigation start), `navigationCommitted` (final url, at commit — after the document response, before parse), `domContentLoaded`, `load`, and `historyUpdated` for same-document changes. The commit signal is a first-class engine milestone (`NavigationMilestone::Committed`, fired from `load_html_impl` and the local `navigate()` path) carried as `TargetEvent::NavigationCommitted` through the same hooks and deferred-drain sites as Started, so every navigation path that produces a Started also produces a Committed — navigate (both paths), reload, `goBack`/`goForward` traversal, and the interception-armed live-hook path — and failed navigations produce Started only. Puppeteer 25.18.1 gates its load wait on this event, so M97's all-navigation-timeout red is cleared with no client-side change. Two 25.18-exposed gaps were fixed alongside: ordinary network events now carry `isBlocked: false` (the field is required by `Network.BaseParameters`; 25.18 overwrites the stored value on every network event) and the PUA key table gained U+E006 (Enter). The gate pin stays puppeteer-core 25.18.1 exact; the regression suite is 96 scripts (the new raw-WS `raw-navigation-committed-bidi.mjs`, counted by a named run in the regressions driver since no glob covers it). COMPATIBILITY.md gains a "Since M98" clause in the BiDi row; the M97 clause stays as the historical record of the red. The 25.16.0 backup tree is retired.

## §3.101 — M99: the React stall is a missing `window.location.hash`, not a scheduler gap

The diagnosis milestone for the M95 H1 stall proves the render
never fails for scheduling reasons: React's scheduler works in
Veyra (a minimal global-React render mounts in 200 ms; the real
bundle's slice fires, the work loop runs to the throw). The stall
is a missing Web API: `window.location` exposes only `href`, and
React Router's hash history reads `window.location.hash.substring
(1)` on its first render, throwing a TypeError that React catches
internally and recovers from by emptying the root and never
rescheduling — invisible to the driver, to `script_errors()`, and
to every earlier probe, until the console was wrapped before the
bundle ran. Two structural facts fall out of the investigation.
First, the timer/clock machinery is shared, not per-server: the
10 ms idle tick lives in the shared `EngineActor` thread, reused
verbatim by the BiDi server, so BiDi pumps timers and advances
`performance.now()` exactly like CDP — the plan's "BiDi never
pumps" premise was wrong, and there is no BiDi tick-loop fix to
name. Second, `performance.now()` is frozen between ticks by
design (`state.now` is set only in `tick()`), which on Veyra makes
React's 5 ms yield deadline unreachable — the work loop cannot
yield by time here, which is why the slice runs to completion (or
to the throw) instead of suspending. The named fix is a Location
surface (`hash`/`pathname`/`search`/`protocol`/`host`/`hostname`/
`port`/`origin` + `document.location` alias) plus fragment
plumbing: `VeyraUrl` drops fragments at parse time and
`document_url` loses them, while `pushState`/`replaceState` keep
them in history entries, so the fix must prove the fragment
survives a hash navigation. No COMPATIBILITY.md change — this
milestone changes no behavior.

## §3.103 — M100: fragments are part of the URL now, and React mounts

The Location surface is complete: nine getters on
`window.location`, `document.location` the same singleton,
`URL.prototype.hash` real instead of hardcoded `""`, and —
the structural part — the fragment is now a field of
`VeyraUrl` (`fragment: Option<String>`) rather than a string
the parser throws away. `to_display()` stays fragment-free
on purpose: it is the fetch form, and fragments never go on
the wire. The document URL is minted with `to_href()` (or
the equivalent re-attach around the fetch), so
`document_url` carries the fragment through load
navigation, pushState/replaceState, and traversal, while
fragment-only changes update the tab URL, the current
history entry, and the live runtime URL in place without
refetching. The payoff is the headline of Phase 5 so far:
the real React 19.2.5 TodoMVC bundle mounts and commits in
Veyra on both drivers (h1 "todos", lanes clear, zero
driver-visible errors) — the M95 H1 / M99 stall is closed
by a missing API, not by a scheduler change. Two things
the milestone deliberately did NOT do, and why they matter:
it did not add `hashchange` dispatch (so a plain-anchor
click changes the URL and nothing listens — the app's Router
subscribes only to `popstate`, which is why the hash gate
drives pushState + synthetic `popstate`), and it did not
add the `on*` handler properties (so React 19 still takes
its IE `attachEvent` fallback for input-value tracking —
`attachEvent` is now a real registration, but the tracking
itself is inert until GlobalEventHandlers exist). Both are
named follow-ups, not hidden gaps. Remaining deviations:
`URL.href`/`toString` still omit the fragment, fragment-only
anchor clicks update the current entry instead of pushing,
and redirect fragments do not reach the document URL.

## §3.104 — M101: the `on*` family exists now, and React stops using the IE path

`window.onpopstate` was a one-off (M57); M101 generalizes
it into the whole family. One static table — the two
WHATWG mixins, 94 names — drives one install loop on the
global object and one on the node proto, and the
Document inherits the node proto's accessors through the
chain, so there is no third install site. The setter
semantics are the `onpopstate` setter verbatim: remove
the old handler first (retain the listener vec, delete the
ref), then store the new function as a `ListenerEntry` in
the same map `addEventListener` uses — which is why the
handler fires through the existing dispatch and why no
dispatch code changed at all. The one place the naive port
would have broken is the removal side: `removeEventListener`
matches by callback identity against every entry in the
vec, including `on*` entries, so the implementation now
skips entries whose ref id is a live `on*` handler (in
both `removeEventListener` implementations and in
`detachEvent`). The payoff is the headline the M100
follow-up promised: `"oninput" in document` is true, and
React 19's input-value tracking takes the modern path —
the mount gate proves `attachEvent` is never called after
mount + focusin on either driver, where before M101 the
same mount failed on a `TypeError: not a callable function`
from React's IE fallback calling the then-missing
`attachEvent`. Two deliberate deviations are named, not
hidden: window-only handler names (`popstate`,
`hashchange`, `message`, …) are also present on
Document/Element (the plan's gate required the `in`
sweep on all three targets), and `window.onerror` /
`onbeforeunload` get the plain `EventHandler` treatment
with no `ErrorEvent` semantics. Remaining: `hashchange`
dispatch (M102) — the accessor exists, nothing fires it
yet — and `addPreloadScript` `contexts` scoping (the BiDi
mount script works around it with an inline shell script).

## §3.105 — M102: `hashchange` finally has something to listen to

M101 installed the `onhashchange` accessor and M102 is the
dispatch that makes it live. The method mirrors
`dispatch_popstate` line for line — plain `Event`,
`oldURL`/`newURL` as own-properties in href form, through
`dispatch_event_at_window` — because the codebase already
had a proven shape for "a window event with payload
attached as own-properties", and a second shape would have
been churn. The interesting part is not the method but
where it is called and, more importantly, where it is NOT
called. It fires in exactly two places: the fragment-only
in-place update in `apply_fragment_only`, and the
traversal landing site next to `dispatch_popstate` — and
in both places only when the fragment actually changed.
`pushState`/`replaceState` fire nothing (the M100
hash-gate's spec-negative, now re-proven at both levels),
same-fragment clicks fire nothing, and a full navigation
fires nothing. The traversal site is the subtle one: it
captures the pre-traversal entry URL before the traversal
runs, then compares display forms and fragments after
landing — a traversal to a different document loads fresh
and fires no `hashchange`, while a traversal between two
entries that differ only in the fragment fires it (with
`popstate` firing as well, as it does for every
traversal). The remaining M100 deviations next to this
work are untouched on purpose: fragment-only clicks still
update the current entry instead of pushing, and there is
still no `HashChangeEvent` constructor — the event is a
plain `Event` with `oldURL`/`newURL` own-properties, the
same honest treatment `popstate` gets.
## §3.106 — M103: one XPath core, two surfaces (`document.evaluate` + `locateNodes`)

The XPath engine is a single Rust core in `veyra-js`
(`xpath.rs`, ungated like `inner_text` — Boa-free, so the stub
build links it too) feeding two surfaces. The core is the
`xpath-eval` 0.4 crate (vetted: no `unsafe`, zero deps, MIT,
conformance reproduced) behind a thin adapter: `XNode`, a
`Copy` handle (raw `*const RefCell<Node>` + attribute index +
a reference to a per-evaluation document-order map),
implements the crate's `Node` trait; `XpathDoc` (root `Rc` +
order map) implements `Document`. `parse_xpath` parses once
and collects distinct prefixes so the binding can pre-resolve
them with JS calls before evaluation (the crate's namespace
hook is a plain `Fn` and cannot call back into JS);
`evaluate_xpath` returns an `XpathOutcome` with the node-set
sorted into document order plus the three scalar conversions
pre-computed from the crate's `Value` while it is alive.
The adapter's data-model choices are the interesting part:
HTML elements report no namespace (unprefixed `//div` must
match, per the crate's name test and per browsers), SVG/MathML
report their real URIs, the doctype is invisible to every axis
(only observable as a context node, reported as `Comment`),
and `id()` returns empty (Veyra has no DTD info, so no
attribute is an ID attribute).

The JS surface (`xpath_bindings.rs`, js-gated) is
`document.evaluate` on the document proto plus the
`XPathResult` global and result proto, with result state held
as native data on the JS object itself (the `EventData`
pattern — the `Rc` is what lets `this_xpath_result` hand out
the LIVE state so `iterateNext` mutates the object's own
index). The BiDi surface is one arm in `bidi_nodes.rs`:
`BidiLocator::Xpath` evaluates per start node over the same
core, node-set only, deduped by pointer, capped by
`max_node_count` — the locator parsing, `startNodes`, and
serialization plumbing from M53 were reused untouched; only
the rejection was removed. Test gating follows the
`hashchange.rs` precedent: engine tests that need the runtime
carry `#[cfg(feature = "js")]` so the TND set stays at 47.
Two pre-existing gaps were found by gate diags and are NOT
M103 scope: inline `onclick="..."` attributes are never wired
(`addEventListener` works), and BiDi `waitForSelector` on a
not-yet-present node fails for ALL selectors (the WaitTask
poller promise settles only on a later frame/mutation and
`script.callFunction` gives up after one drain) — the CDP path
works. Both are named follow-ups.
## §3.107 — M104: fragment navigation is a push, not a replace

`apply_fragment_only` (`crates/veyra-engine-api/src/lib.rs`)
now pushes instead of replacing: a fragment-only anchor click
creates a new `HistoryEntry` (url = the href, title/html cloned
from the current entry — the same shape `pushState` uses, so
traversing back to it re-loads the same document from stored
HTML) and lets the reused `History::push` truncate the forward
entries. Three details make the push correct rather than merely
present. First, the state slot: the current entry's state is
captured before the push (`history_state_for`, which syncs the
vector first) and written into the new slot after
`sync_history_states` resizes the vector to the new history
length — the resize also drops the truncated forward entries'
slots, so the state vector and the history stay in lockstep
(the same shape as the `PushState` arm's slot write). Without
the carry, the new entry's slot would be `None` and
`history.state` would silently clear on a fragment click.
Second, the live runtime is told: `set_document_url` (as
before) plus `set_history_length` (new — the length the JS
accessors read moves with the push). Third, the same-fragment
early return sits before the state capture and returns `true`
with zero side effects: it IS a fragment-only navigation, so
the drain must not fall through to a full navigation, and
`None` vs `Some("")` still counts as a fragment change (the
M102 rule — removing the fragment pushes and fires).
`hashchange` is unconditional in the body because the early
return guarantees the fragment changed. Nothing else moves:
the traversal landing site already dispatched popstate plus
fragment-only hashchange, so `back()`/`forward()` walk the new
fragment entries with no new code; the actor's same-document
URL-change detection already emits `navigatedWithinDocument` /
`historyUpdated`, so `page.url()` stays current with no new
code. Cost: each pushed fragment entry clones the document
HTML, like pushState — bounded by the M47 20-entry cap, no new
memory behavior.

## §3.108 — M105: the await path waits in real time (BiDi only)

`BoaRuntime::await_promise_value` takes a bound,
`wait: Option<Duration>`. `None` is the M35 contract
unchanged: 10 rounds of `drain_jobs()` + `tick
(Instant::now())`, then the honest "promise did not settle
after draining jobs" error. `Some(d)` adds a second loop
after those rounds: while the promise is pending and the
deadline (now + d) has not passed, sleep 5 ms, drain jobs,
tick with a freshly read `Instant::now()`. The fresh
`Instant` per slice is the whole fix — `tick(now)` sets
`state.now = now` and fires timers with `due <= now`, so a
sleeping loop advances the virtual clock and future timers
become due; a tight loop never advances it. The promise
state is checked after every slice, so a 500 ms timer
resolves the wait at ~500 ms, not at the bound. The bound
threads through the runtime (`eval_awaited`,
`call_function_on`, `call_function_on_inner`, the
`JsRuntime` trait and its stub), the engine
(`evaluate_js_awaited`, `call_function_on`), and the
devtools actor (`EngineCommand::Evaluate` /
`CallFunctionOn` gain `await_wait`; `Actor::evaluate` /
`call_function_on`, the handler, and `evaluate_on_tab` /
`call_function_on_tab` thread it). BiDi passes 30 s
(`BIDI_AWAIT_WAIT`, `dispatch.rs:61`) from both
`script.evaluate` and `script.callFunction` when
`awaitPromise` is set; CDP passes `None` from
`Runtime.evaluate` and `Runtime.callFunctionOn`. The 30 s
bound matches Puppeteer's default `waitForSelector`
timeout; after it, the error string is identical, so the
`is_host_error` mapping in both dispatchers is untouched.
The actor thread is blocked for the duration of the wait —
there is no BiDi cancellation for in-flight commands, so
after a client-side timeout the server command runs to its
bound (the gate's post-timeout evaluate takes ~28 s and
still returns 1). Interval timers fire on schedule during a
long wait (gate: `__ticks` = 323 across ~34 s). Nothing
else moves: `tick`, the 10-round drain, `MutationObserver`,
and timer machinery are reused untouched.

### §3.109 M106 — Inline event handlers (lazy compile at dispatch)

`sync_inline_handler` (`crates/veyra-js/src/events.rs`) runs at
the top of `run_phase`, before the listeners snapshot: it reads
`node.get_attribute("on{event_type}")` and reconciles it against
`HostState::node_inline_handlers: HashMap<(usize, String),
InlineHandlerState { last_attribute, ref_id }>` (`runtime.rs`).
Attribute == last → nothing; changed → the attribute wins:
`remove_live_on_handler` (`bindings.rs`) removes the live `on*`
entry of either kind (IDL in `node_on_handlers` or inline in
`node_inline_handlers`, `__cb_` refs deleted, `last_attribute`
kept), then `compile_inline_handler` evals
`(function(event){\n<body>\n})` in the global scope and the
result is pushed as a bubble-phase `ListenerEntry` — `this` is
the node wrapper and the event object the single argument, both
already supplied by `run_phase` via `call_stored_callback`, so
no new call path exists. Compile failure pushes NO entry and
records the error once via `errors_staging` (M96). The M101
node getter syncs first (compile-on-read) and returns IDL-if-live
else inline-if-live else `null`; the setter calls
`note_inline_attribute` first (baseline without compiling) so
most-recent-writer-wins holds exactly. `removeEventListener` /
`detachEvent` skip live `on*` entries via `is_live_on_handler`
(IDL or inline). Only the 94 `EVENT_HANDLER_NAMES` have content
attributes. One `on*` slot per (node, type); the spec scope
chain is Tier 2 (Boa `with` probe-verified feasible).

### §3.110 M107 — BiDi sandbox realms: a registry, not a second JS context

`SandboxRegistry` (`crates/veyra-bidi/src/server.rs`) lives
in `ServerState` beside the sessions and the network routing
map: `HashMap<(u64, String), String>` (tab id, sandbox name)
→ realm id, plus a per-context counter. Realm ids are
`realm-<tab>-<n>` (`n` from 1), stable across navigation —
the destroy+create pair reuses the same id, mirroring the
default realm. `script.createRealm` (`dispatch.rs`) is the
only new command: window+sandbox registers (idempotent) and
returns `{"realm"}`, with a `realmCreated` on first creation;
the other shapes error honestly (no sandbox → `invalid
argument`, dedicated-worker → `unsupported operation`).
Learned sandboxes are the load-bearing half: `script_evaluate`
/ `script_call_function` register a `(context, sandbox)`
pair on first sight and prepend a `realmCreated` to the
returned events, because Puppeteer never sends `createRealm`
and its isolated realm is purely event-driven. The
`ContextsRecreated` forwarder arm emits ONE `Vec` — default
destroy+create, then one destroy+create pair per registered
sandbox in registration order, same ids, new origin. The
`Destroyed` arm emits a `realmDestroyed` per sandbox and
drops the entries (first-wins across connections — a
single-consumer forwarder would be a server change, named
follow-up). `getRealms` lists sandboxes with the `sandbox`
field; `parse_script_target` resolves `realm-<tab>-<n>`
against the registry. The sandbox is a named alias onto the
tab's single Boa global — there is no second JS context, and
the first isolated-realm call on a page costs ~280-340 ms
while Puppeteer learns the realm id and reinstalls its
utility. `script.createRealm` is a Veyra extension ahead of
the published WD (TR 2026-02-10 has no such command; the
WD's model is get-or-create via evaluate/callFunction
targets) — re-vet if the WD adds it.

### 3.111 Per-context init scripts + BiDi evaluate-then-call (M108)

Init scripts (`Engine::init_scripts`) are now records `{id, source,
contexts, from_bidi}` instead of bare `(id, source)` pairs. The run
site (`run_scripts`, which follows `setup_js_for(active_tab.id)` on
both navigation paths) filters by the loaded tab's id: `contexts:
None` runs everywhere (the old global behavior), `Some(ids)` runs
only on those tabs, in registration order. A BiDi-registered script
(`from_bidi`) is evaluated and, if the completion value is callable,
invoked with `this` = undefined and no arguments
(`BoaRuntime::call_value_if_callable`, wired through
`ScriptEntry::invoke_if_callable` in the executor's Classic arm); a
CDP-registered script executes as a classic script, exactly as
before — the two contracts differ because Playwright sends
self-invoking sources over CDP while Puppeteer sends a non-invoked
arrow function over BiDi. The WD-faithful parenthesized evaluation
(§7.6.4.3) is deliberately NOT done: it would turn the M96
bare-statement preload contract into a SyntaxError, so Veyra's
contract is a documented superset (evaluate as script, call if
callable) and a non-callable completion is silently skipped instead
of the WD's TypeError. Preload scripts remain stored engine-global
and shared across BiDi sessions (the WD stores them per session) —
session-scoped storage is a named follow-up.

### 3.112 Inline-handler scope chain (M109)

An inline handler (`onclick="..."` and the other 93 M101 names) now compiles with the spec scope chain (WHATWG HTML §8.1.8.1): at compile time `compile_inline_handler` (events.rs:286) resolves the element, its form owner (`form_owner`, events.rs:245 — listed elements only, nearest ancestor `<form>`), and the document, stashes the three wrappers in `__veyra_refs` under per-handler keys (`__scope_el/doc/form_<ref>`), and emits a function expression that binds them to `var __veyra_scope_<d|f|e>_<ref>` locals before entering nested `with` blocks (element innermost, document outermost, global outside all `with`s). The form `with` is omitted when there is no form owner. Because the scope objects are captured at compile time, the chain is static: moving the element to another form does not rebind it. Compile failure drops the stashed scope objects. `HTMLElement.title` now reflects the `title` content attribute (default `""`), on the shared Element proto. The `form` ATTRIBUTE case is out of scope (no `element.form` getter, no form named getter) — a named follow-up.


### §3.113. M110 — deferred JS lifecycle events

The navigation sequence now has two dispatch layers: the protocol layer (BiDi/CDP `domContentLoaded` at step 3, unchanged since M44/M80) and the JS layer, deferred until after `run_scripts()` at both sequence sites. The JS layer is three `BoaRuntime` methods (`dispatch_dom_content_loaded`, `dispatch_load`, `dispatch_readystatechange`, each with a no-js stub) reached through thin `dispatch_js_*` Engine helpers that no-op without a runtime. The Interactive `readystatechange` notification is deferred with the DCL for the same reason (an in-flip dispatch at step 3 fires before any page script registers); the Complete flip still dispatches in-flip inside `set_ready_state_for_active_tab`, which is the single choke point for readyState changes, so both flips are covered and no call site can forget one. The `<body onload>` bridge in `dispatch_load` syncs the inline handler first, then invokes only the live `on*` entry (IDL first, else inline) with `this` = the body wrapper. `document.onreadystatechange` lives on the Document proto only, installed via the extracted `install_event_handler_accessor` (the same accessor every other `on*` uses); it is deliberately absent from the shared `EVENT_HANDLER_NAMES` table, and there is no `onreadystatechange` content attribute. The gate fixture pattern for multi-line pages is a local HTTP server (M106/M109 pattern), because multi-line `data:` URLs are misclassified as search queries — a named follow-up in `parse_url`/`resolve_input`.

### §3.114. M111 — runtime-per-sandbox (shared document, separate globals)

`HostState` is split: `SharedDocState` (`Rc<RefCell<SharedDocState>>`, one
per document, holds all DOM truth + the hooks + `next_ref_id`) is shared by
every runtime of the tab, while each `BoaRuntime` keeps its own per-realm
JS state (`refs`/`__veyra_refs`, `wrapper_cache`, listener tables, timers,
observers, staging buffers). `BoaRuntime::new_sandbox(shared)` mints a
fresh Boa `Context` (own global, own module loader) over the same shared
doc; `TabJs.sandbox_runtimes: HashMap<String, BoaRuntime>` holds one per
sandbox name, created lazily by `ensure_sandbox_runtime` and released
together with the main runtime on navigation. The BiDi actor threads
`sandbox: Option<String>` through evaluate/callFunction/disown/
node-for-object/serialize; `drive_await` ticks all runtimes while an
awaited promise settles; a shared mutation log makes `MutationObserver`
cross-realm; sandbox dispatches queue one `PendingInlineDispatch` each,
replayed in the main runtime by the engine drain after the sandbox JS
entry point (deferred, not synchronous — same deferral class as
history/submit/navigate). Cross-realm event dispatch is otherwise still
main-realm-only: `addEventListener` listeners registered in main do not
fire on a sandbox dispatch, and `stopPropagation`/`preventDefault` from a
main handler do not feed back into the sandbox walk. Sandboxed preload
scripts (Tier 2) run eagerly at navigation in their sandbox realm.

### §3.115. M112 — one queueing helper for both dispatch paths

The M111 deferred drain now covers every node dispatch from a
sandbox realm. `queue_inline_dispatch(state, target, event_type,
bubbles, cancelable)` in `events.rs` is the single queueing
implementation (M111's block, same `is_document_realm` guard);
`dispatch_js_event` (fresh events: `.click()`, focus/blur,
change/input, reset, engine input) and `dispatch_event_at_node`
(already-constructed events: `dispatchEvent()`, form submit)
both call it — the paths are disjoint, so a dispatch queues
exactly once. The drain replay is unchanged (`dispatch_event_for_drain`
runs the full main walk on the main runtime, so the guard makes
re-queueing impossible). Semantics pinned by tests: a sandbox
dispatch does NOT run main listeners or inline handlers
synchronously inside the dispatching evaluate; the drain replay
at the next command runs BOTH (full walk), exactly once per
dispatch. Engine input (`dispatch_event` → `after_js`) also
drains queued dispatches, so the guarantee is stronger than the
BiDi-only contract.

### §3.116. M113 — the drain reaches window dispatch

`PendingInlineDispatch.target` is now a `DispatchTarget` enum
(`Node(NodeRef) | Window`), and `queue_inline_dispatch` is the
single queueing implementation for all three disjoint dispatch
paths — `dispatch_js_event` and `dispatch_event_at_node` (node
targets, M112) plus `dispatch_event_at_window` (window targets,
new in M113, queued before the walk). The drain replay branches:
Node entries go through `dispatch_event_for_drain` (unchanged);
Window entries go through the new
`dispatch_event_at_window_for_drain`, which builds a fresh
event in the main runtime and runs the full window walk — main
`addEventListener` AND `on*` window handlers, exactly once per
dispatch, with no body-onload bridge (that belongs to
`dispatch_load` only). The node-dispatch window phases were
already covered: a node replay runs `run_propagation_walk` in
main, which runs the main window phases. Semantics pinned by
tests: a sandbox `window.dispatchEvent` does NOT run main
window listeners synchronously inside the dispatching evaluate;
the drain replay at the next command runs them; the sandbox's
own window listeners still fire synchronously in the sandbox
walk; a main-realm `window.dispatchEvent` is unchanged
(synchronous).

### §3.117. M114 — the JS clock is refreshed at the engine entry, not in the runtime

`HostState.now` is the single clock behind `setTimeout` due
times (`due = now + delay`) and `performance.now()`, and it
moved ONLY in `tick()`. A blocking command starves the idle
tick, so the clock went stale for the whole command — the
next timer was born already overdue. M114 adds the smallest
primitive that fixes it without touching the runtime's
driven-clock contract: `BoaRuntime::refresh_now()` (a clock
set, not a tick — fires nothing, drains nothing), applied by
`Engine::refresh_js_clocks()` to every runtime of every tab,
invoked once at the top of the actor loop's `Ok(cmd)` arm —
the one place every BiDi and CDP command passes through. The
layering is the point: the raw runtime keeps its testable
contract (`now` moves only via `tick()` with an explicit
`Instant`), and the server path gets wall time at command
start. Two invariants for future work: (1) never call
`refresh_now` from any runtime JS entry point — the M111
revert proves that shape breaks the driven-clock tests;
(2) never poll the CDP server faster than the idle-tick
window — a tight poll loop starves `recv_timeout` and the
timer never fires (M114 §3.1).

### §3.118. M115 — preload scripts run in registration order across realms

`run_scripts` used to partition init scripts by realm — main
first, sandboxed after — regardless of when each was registered.
That contradicted the WebDriver BiDi spec: §7.6.2 iterates the
session's preload-script map once, in insertion order, and runs
each script in its own realm. M115 deletes the partition and runs
one loop over the matching scripts in registration order, each as
its own executor call in its own realm. The per-script microtask
drain inside `veyra_js::run_scripts` (after every entry) makes the
one-at-a-time shape semantically identical to the old single-slice
call for group-0 classic scripts — the order change is the only
behavioral difference, and it is the spec's order. One honest
deviation remains: cross-session order is global registration
order, because init scripts are stored engine-globally with no
session owner (M117 closes it).

### §3.119. M116 — the first-use tax is already gone; lazy stays

The M107 first-use tax (280–340 ms for the first isolated-realm
call) no longer exists: M111's runtime-per-sandbox split brought
it to ~20 ms debug / ~3 ms release, and M116 measured it twice
over. Pre-creating sandbox runtimes at navigation would cost
~19 ms per registered sandbox on every navigation to save ~20 ms
once — a net loss, and it cannot help a never-seen sandbox name
anyway. The lazy shape stays: runtimes are created on first use
(`ensure_sandbox_runtime`) or eagerly by `run_scripts` for
sandboxed init scripts, and navigation releases them all. The
new gate pins this: its nav-cost assertion (navigation delta <
first-evaluate saving) is the tripwire a future pre-create
attempt must beat. One number to remember for future work:
navigation already pays ~+5 ms per registered sandbox for
destroy+create event emission alone — event traffic, not
creation.

### §3.120. M117 — preload scripts are owned by their session

An `InitScript` now carries an owner: `Global` (CDP scripts,
engine-global, removed by id alone) or `Session(id)` (a BiDi
session's script, pruned when the session ends — `session.end`
or connection close). The session id rides the BiDi dispatch
into `addPreloadScript`/`removePreloadScript`, and the actor
gained `RemoveInitScriptOwned` / `RemoveInitScriptsOfSession`
commands (the BiDi server reuses the shared actor verbatim, so
both servers get them). Cross-session removal answers `no such
script`, exactly like an unknown id — by design, so sessions
cannot probe each other. One honest limit remains: while a
session is alive, its scripts still run on other sessions'
tabs (the engine carries no session id through navigation);
closing that needs option (b), full per-session storage, which
no real driver needs today. `run_scripts` itself is untouched —
M115 registration order is preserved.

### §3.121. M118 — module identity is per-realm, proven by probe

One module map per realm: each runtime (main or sandbox)
builds its own `VeyraModuleLoader` with its own parsed-module
cache, so the same URL imported in two realms yields two
distinct namespace objects, the module body runs once per
realm, and exported mutable bindings are isolated per realm
— while two imports of the same URL in the SAME realm return
the identical namespace and run the body once. Proven by two
new engine tests and a 5-assertion BiDi gate (all first-run
green, zero engine change); the probes stay as permanent
regressions. A direct cross-realm `===` on namespaces is
unobservable by design, so the proof is the observable
consequences plus a Rust-level identity assertion.

### §3.122. M119 — one shared `onload` slot, `this` = Window, sandbox load delivered

`window.onload` and the body's `onload` (attribute or IDL)
are one slot — the window slot — with last-writer-wins in
both orders; the handler runs with `this` = the Window per
the spec's own example. The M110 body bridge is deleted.
The redirect is name-based over the 24 window-reflecting
names, so the whole set unifies at once (only `load` is
gated end-to-end). Sandbox realms get an engine-driven
`load` after the main dispatch: direct per-runtime
delivery, not a drain (the drain replays sandbox
dispatches in main; a queued load would double-fire
there). A sandbox `onload` set after load never
retro-fires.

### §3.123. M120 — dedicated worker realms

A worker is a third per-tab runtime kind beside main and sandbox: `TabJs.worker_runtimes: HashMap<u64, WorkerRuntime>` (engine `lib.rs:179`), one `BoaRuntime` per worker created by `BoaRuntime::new_worker(&shared)` from the main runtime's shared doc state, ticked by `Engine::tick_js` like sandboxes (same thread — Boa `Context` is `!Send`, see ED §127). The worker scope is installed by `worker_bindings::install_worker_globals` (`self`, `postMessage`/`onmessage`/`onerror`, timers, `console`, `URL`, `Event`/`CustomEvent`/`MessageEvent`, `crypto`, `close()`); the page-side `Worker` host object queues `WorkerAction::Create` / `Terminate` / `TerminateHost` through `SharedDocState` (`worker_actions`, `worker_inbound`, `worker_outbound`, `worker_pending_by_host`), drained by `Engine::drain_worker_actions` / `drain_worker_outbound` before the submit/navigate drains. Worker CDP target ids mint from `WORKER_TARGET_ID_BASE = 1 << 40` (`lib.rs:286`) so a worker session can never be mistaken for a tab session in the CDP server's raw-u64 session map. BiDi worker realms are `realm-worker-<n>` in a `WorkerRegistry` (`veyra-bidi server.rs:243`), keyed by CDP target id; `realm_info_for_worker` emits `{realm, origin, type: "dedicated-worker", context, owners: [owner]}` with exactly one owner (the tab's default window realm). `backfill_workers` learns live workers from the engine (`actor.list_targets`) on `getRealms` and on `session.subscribe` — the subscribe backfill is new (no backfill existed even for sandboxes). CDP: `TargetInfo::worker`, `worker_created_texts` routes `attachedToTarget` to the owning page's sessions (Playwright's frame session), `worker_parents` maps worker target id → owning tab id for the detach copy. Navigation kills a tab's workers (`kill_workers_of_tab` in `setup_js_for` Phase 2, before the old `TabJs` is removed, and in `drop_tab_js`).

### §3.124. M121 — the merged walk: cross-realm dispatch is synchronous, the drain is deleted

`TabJs` runtimes are shared (`SharedRuntime = Rc<RefCell<BoaRuntime>>`) for main, per-sandbox, and per-worker alike. A sandbox runtime's `HostState.merged_peer` points at the tab's main runtime; a dispatch originating in a sandbox builds a `MergedPeer` (the main runtime + its wrapper of the shared `EventState`) once at walk start, and each node/phase runs the sandbox phase first, then the main phase (`run_phase_merged_main` / `run_window_phase_merged_main`), with the peer borrowed per phase only. The main phase runs main's JS listeners (snapshot, `once` removal from the main list, content-attribute inline handlers compiled in main via `sync_inline_handler_for_dispatch`), never Rust listeners (they ran once, in the sandbox phase). Both call sites skip the merged phase when propagation is already stopped, and end the walk when the main phase stops propagation. The feedback channel is the shared `EventState` — a main `stopPropagation` / `preventDefault` lands in the exact cell the sandbox walk reads after each phase. `dispatch_event_at_window_local` passes `&None` (M119 load, no merge). The deferred drain is deleted entirely: `queue_inline_dispatch`, `PendingInlineDispatch`, `SharedDocState.pending_inline_dispatches`, `take_pending_inline_dispatches`, `dispatch_event_for_drain`, `dispatch_event_at_window_for_drain`, the engine's `drain_pending_inline_dispatches` + its 4 call sites, and the `DispatchTarget` re-exports — 0 references remain. Order is Veyra-defined sandbox-first per node/phase (the spec's global registration order needs a shared listener registry — follow-up, not built here).

### §3.125. M122 — one process, one engine, two listeners

`veyra both` (CLI) starts ONE `EngineActor` via `DevToolsServer::start_shared` (one `browser_id`, the CDP `browser_ws_url`, one broadcast channel, one shutdown channel) and hands the actor + shutdown Sender to `BidiServer::start_with_actor` (no second engine, no second browser id, no events channel — the actor carries the broadcast Sender). Both `serve` loops take `Option<JoinHandle<()>>` and are spawned with `None` in combined mode; the `CombinedServer` handle (in `veyra-cli`, the only crate depending on both servers) holds the two servers + the engine handle, no actor clone, and joins the engine thread exactly once, after both server threads, in `shutdown()`/`wait()` (both idempotent; `Drop` calls `shutdown()`). A close from either protocol signals the shared shutdown Sender and stops both listeners. One blank page at startup (tab 1, shared). Tab ids are engine-minted in one id space; the M50 interception map is created inside `EngineActor::start`, so there is one map keyed by tab id by construction; worker events flow through the actor's broadcast to both servers; the M114 clock refresh covers both protocols in the one actor loop. Both listeners bind loopback-only (asserted by the unit test on both bound addresses). The single-protocol `start` paths are untouched (they pass `Some(engine_thread)`).

### §3.126. M123 — pool hygiene + retry-once live entirely in `veyra-net`

The fix touches one crate and one layer: `HyperTransport` construction
(pool idle timeout 4 s + Tokio timer) and the `fetch_async` funnel
(retry-once). Nothing above the transport changes — no engine, adapter,
or protocol code — because the defect was below them all: a pooled
connection the server had already closed. Two placement facts matter
for future work: (1) hyper-util's `pool_idle_timeout` does nothing
without `pool_timer`, so the two settings are a pair, never one alone;
(2) the retry sits in `fetch_async`, not in `Transport::send`, because
`send` consumes the `Request` — a retry there could not be tested
through the `FlakyTransport` seam, and the seam is what pins the
Connect/Io-only, safe-method-only, exactly-once contract. The
`retried_this_hop` flag resets per redirect hop, so a multi-hop
redirect does not spend its single retry on the first leg. The
permanent gate (`puppeteer-stale-keepalive-bidi.mjs`, 8 checks, 25 s
idle) is the first gate that proves a transport-level defect through
both drivers; regressions move 138 → 139.

### §3.127. M124 — one serializer, two forms, and the boundary between them

Veyra has two URL string forms by design: `to_display()` (fetch-safe,
fragment-free) and `to_href()` (the WHATWG serialization, fragment
included). M124 is the first milestone that exercises the boundary
between them in the open: four JS-visible getters switch to `to_href()`
while five fetch/hook/origin sites stay on `to_display()`. The rule
that falls out of it, for every future binding: a getter that returns
a URL to JavaScript serializes it (fragment included); anything that
puts a URL on the wire, into a cache key, or into an origin
comparison uses the display form. The two forms live on the same
`VeyraUrl`, so the boundary is a call-site choice, not a second
type — which is exactly why the builder's verdict list over ALL
`to_display()` callers is the proof artifact that matters here, not
the four changed lines. The permanent gates
(`puppeteer-url-href-bidi.mjs`, `playwright-url-href.mjs`, 9 checks
each) pin the boundary from both drivers; regressions move 139 → 141.

### §3.128. M125 — a setter is a queued navigation, not a new one

`location.href = x` is the first Location mutation Veyra
implements, and it adds zero navigation machinery: the setter
is a thin adapter (coerce, resolve, queue) over the
`NavigateAction` + `after_js_for` drain that form submits
(M67) and anchor clicks (M104) already use. That is the
pattern worth naming, because the next Location setters
(`hash` first) will follow it exactly — the drain is the
navigation, the binding is only the trigger. Two consequences
fall out of sharing the drain. First, the fragment-only rule
is inherited for free, including its same-fragment no-op —
which is exactly where the setter diverges from Chrome
(Chrome reloads a byte-identical URL; Veyra no-ops), because
the drain cannot tell a setter assignment from an anchor
click. A source tag on `NavigateAction` would buy that
distinction back, if a milestone ever needs it. Second, the
setter is realm-agnostic for free: sandbox runtimes share the
same `SharedDocState` and its `navigate_actions` queue, so a
sandbox `location.href` assignment navigates the tab (M111
invariant) with no extra wiring. The permanent gates
(`puppeteer-location-href-bidi.mjs`,
`playwright-location-href.mjs`, 8 checks each) pin all of
it from both drivers; regressions move 141 → 143.

### §3.129. M126 — the mouse path joins the focus model instead of building one

Click-to-focus adds no focus machinery at all: the fix is a
six-line call site in the `Pressed` arm that reuses
`focus_element` — the same function `element.focus()` has
called since M66, with its blur/change ordering, selection
preservation, and `focus`/`focusin` dispatch intact. The
only new code is the seam, `BoaRuntime::focus_node`, and it
exists for one reason: crates. `focus_element` is
`pub(crate)` in `veyra-js` and the engine crate cannot reach
it, so the seam is a one-line `pub` forwarder — the plan's
`pub(crate)` suggestion was wrong on exactly this point,
and the compiler proved it (E0624). The lesson worth
recording is about where behavior lives: the mouse path
already returned the information the focus decision needs
(the dispatch bool means "default not prevented"), so the
fix captures a return value that was previously discarded
instead of adding a new channel. And the negative control
did real work here — it caught a gate that passed on the
unmodified tree (`page.type` focuses first), which is the
kind of false-green a driver gate can hide. The permanent
gates (`puppeteer-click-focus-bidi.mjs`,
`playwright-click-focus.mjs`, 9 checks each) pin all of it
from both drivers; regressions move 143 → 145.

### §3.130. M127 — the wait was already a parameter; CDP just never passed one

M127 is the smallest possible fix for the largest
misdiagnosis in the chain: one constant and four
arguments. The real-time wait has existed since M105
as a parameter threaded from the driver through the
actor to `drive_await`; CDP simply passed `None` for
it, and `None` means "error immediately". The
architecture lesson is that a `None` at a seam is a
behavior, not an absence — the M105 gate pinned that
behavior as the contract ("BiDi-only"), and the gate
outlived the reasoning that made it safe. When the
defect surfaced (G2), the first regression run caught
the stale gate before any human did: 146/1, failing
only on the gate that asserted the bug. That is the
system working as designed — a gate that contradicts
the fixed behavior is evidence the gate is wrong, and
the M112 precedent says so explicitly.

The second lesson is about attribution. The Testing #3
G2 row said "BiDi ✗" and "fails in all 4 driver modes",
and the mechanism note blamed a stale context id — both
wrong, both overturned by captures the builder was
required to take before designing (a raw-BiDi repro and
a byte-verbatim WS proxy). The proxy frame table is the
decisive artifact of this milestone: navigate reply
t=209, `executionContextCreated` t=210, the evaluate
t=252, the fast error t=257 — no destroyed context
anywhere in it. The BiDi gate that ships with this
milestone pins behavior that was already correct, and
its header says so; a gate that passes on the
unmodified tree is not a weak gate when the capture
proves there was never a defect on that path. The
permanent gates (`puppeteer-g2-race-bidi.mjs`,
`playwright-g2-race.mjs`, 5 checks each, plus the
corrected `cdp-await-promise-timeout.mjs` with its
30 s bound check) pin all of it from both drivers;
regressions move 145 → 147.

### §3.131. M128 — the error was recorded twice over and reported nowhere

M128 is a dispatch milestone, not a recording
milestone — and that distinction is the whole story.
By M96 the error was already recorded in
`script_errors` (for the drivers) and by the executor
in `outcome.errors` (for the engine); by M101 the
`onerror` slot existed as a stored handler. Nothing
connected the two. The missing piece was a single
call site: the executor's page-script arms, after
`Err`, with a flag that keeps init scripts out.
Everything else — the event object, the 5-arg call,
the guard, the source URL — is assembly of existing
parts: the worker precedent (`call_worker_onerror`),
the M96 `exception_url` mirror, the existing
`boa_to_host`/`host_to_boa` handle for the thrown
object, the existing `run_window_phase` loop with one
special case for the live `onerror` entry.

Two things in this milestone are worth keeping as
habits. First, the plan's premise was checked live
and found wrong in the good direction — Boa DOES
expose lineno/colno, inside its message string, and
the parent's own `js-eval` probes confirmed the
frame-first precedence before the parent believed
it. A premise that says "this information does not
exist" deserves a live probe, not a footnote. Second,
the same probes proved a live M96 gap (line/column
`(0, 0)` in `exceptionDetails`) that the M96 gates
never asserted — a reminder that a gate asserts what
its author thought to check, and the absence of an
assertion is not evidence of a value. The follow-up
(switch `parse_boa_position` to the now-populated
`JsError.line`/`column`) is the cheapest fix in the
chain's backlog, because this milestone did the
populating work already. The permanent gates
(`puppeteer-window-onerror-bidi.mjs`,
`playwright-window-onerror.mjs`, 7 checks each)
pin the behavior from both drivers; regressions move
147 → 149; the JS-compat suite is 72/0/8 — zero
failures, first time since Testing #3.

### §3.132. M129 — the API surface was the missing piece, not the machinery

M129 is the purest "the engine already knew how" milestone in
the chain. The serializer in `veyra-dom/src/serialize.rs` was
complete: every node kind, attribute escaping, void elements,
raw-text elements, comments, the doctype with its PUBLIC/SYSTEM
ids, a 512 depth cap. Nothing in it needed to change. What was
missing was three JS bindings — and the interesting decisions
are all about WHERE they land, not what they do. `outerHTML`
lands on the Node prototype, not Element: the spec says
Element-only, but Veyra's `innerHTML` already lives on Node,
and following the local precedent is what makes the whole
feature cohere — `serializeToString(document)` equals
`page.content()` only because a Document node serializes its
children, doctype included. `document.doctype` needed no
wrapping extension at all: DocumentType nodes were already
wrappable (`prototype_for` → `__node_proto`), they were just
unreachable from JS — an accessor, not a mechanism. The
`XMLSerializer` constructor follows the `URL` pattern
(stateless, plain objects on a stored proto, plain call also
returns an instance) because the serializer has no state to
hold. The negative control is the proof the fix is real: 0/7
on both drivers with the exact A3 symptoms — BiDi's empty
`"Uncaught"` throw, CDP's literal `"undefined"` and
`ReferenceError: XMLSerializer is not defined`. Two flakes
surfaced in the parent's regression run and both were proven,
not waved through: the known Wikipedia 10 s timeout (release
+ 30 s: 4,489 ms) and a first-time worker-realms listing miss
— `page.workers()` empty through a 5 s poll while the worker
itself ran fine on other pages, passing 6/6 in isolation.
That second one is worth remembering next to M130: it is a
missed-event shape under load, but a different mechanism from
M130's (subscribe-time backfill vs `Runtime.enable` replay).

### §3.133. M130 — the event was sent exactly once, to nobody

M130 is a story about a single event that arrived at the
wrong time. Veyra DID emit `executionContextCreated` —
once, at attach, exactly as the protocol describes. The
problem was that the only client that needed it was not
listening yet: Playwright registers its
`executionContextCreated` listener inside the `.then()` of
`Page.getFrameTree`, and it drops the event silently when
the frame does not exist yet in its frameManager. Veyra's
one event died twice — no listener, no frame — and then
`Runtime.enable` only set a flag, so nothing ever came
again. The CDP contract says the event is sent
immediately for each existing context when reporting is
enabled; Veyra was not doing that. The fix is a replay,
not a redesign: on the `false → true` transition of
`Runtime.enable`, re-emit the created events for the
contexts that already exist — main world first, then the
isolated worlds — created-only, because a `destroyed`
for a living context would be a lie. The factoring is
the honest part: the `created` closure already lived
inside `context_recreated_texts`, so the navigation arm
now calls the same function and its wire bytes are
unchanged; the replay and the navigation path cannot
drift apart. Idempotency is the load-bearing property:
a second enable must be silent, or Playwright would
build a second FrameExecutionContext and destroy the
first — and the gate pins it at the protocol level
(1, 0, 1 with the same id), not by assertion in a unit
test that cannot exist (there is no `mod tests` in
`server.rs`). Two observations worth keeping: the
connect-time event in `run_connection` already sends a
context to page-WS clients — Playwright never sees it,
because it attaches via `Target.attachToTarget`, whose
one event arrives too early; and the utility-world
contrast proves the mechanism precisely — `page.$`
hung on the unmodified tree (10,003 ms) while the
utility evaluate resolved on both, because
`createIsolatedWorld` is sent after the listener exists
and Veyra emits its event after the response. The
worker tripwire held without scoping: replay-for-all,
CDP 4/4 + BiDi 6/6 + 6/6.

### §3.134. M131 — the position was already there; the protocol layers were looking in the wrong place

M131 is the shortest fix in the chain and the most
embarrassing one to have needed. The engine had been
carrying the throw position since M128 — `JsError.line`
and `JsError.column`, populated frame-first from the Boa
message by `parse_boa_error_position`, 1-based, exactly
as Boa reports them. But neither protocol layer read
them. Each had its own copy of `parse_boa_position`, a
helper that searched the message for `" at:"` — a
substring that occurs in NO observed Boa 0.22.0 message
shape, because Boa writes positions as `(file:line:col)`
and `at <main> (file:line:col)`, never `at:`. The
helper's own unit test asserted on a synthetic string
(`"Error: boom (unknown at:1:7)"`) that Boa never
emits, so the test was green and the feature was broken
— the classic shape of a test that verifies the helper
instead of the contract. The fix is two lines per
adapter (`saturating_sub(1)` on each field, `None` → 0
honestly) and the deletion of both helpers. The
deletion matters as much as the fix: keeping a broken
parser "just in case" would have left a second source
of truth for the same number, and the next reader
would have had to decide which one to trust. The
interesting structural fact is that all four call sites
— CDP evaluate, `callFunctionOn`, the
`Runtime.exceptionThrown` event, BiDi evaluate — share
one helper per adapter, so one fix healed the result
AND the event in both drivers at once; the M96 comment
already recorded that sharing as deliberate ("reusing
it keeps the two in agreement"), and M131 is the first
milestone to cash it in. Two honest limits survive and
are pinned, not hidden: a module that throws a
primitive has no `.stack`, so its position is (0,0) on
both trees by construction; and a direct parse error
reports `SyntaxError: abrupt end (native)` with no
position at all — Boa simply does not give one there,
so (0,0) is the truthful report. The SyntaxError
correction also settles a small piece of M128 lore: the
`at line 1, col 7 (native)` shape is a `veyra js-eval`
shape, not a protocol-evaluate shape, and the gate's
`eval('{{{')` → (0,4) comes from the first frame,
exactly like every other throw.

### §3.135. M132 — classList: the attribute is the list, and the list is live

M132 is the first milestone in the chain where the plan was wrong
about the spec and the builder was right — twice — because the
builder did what the plan demanded: read the live DOM Standard
before writing code. The plan said every invalid token throws
SyntaxError; the standard splits it, empty → SyntaxError,
whitespace → InvalidCharacterError. The plan said `contains`
throws on invalid tokens; the standard's `contains` steps are a
bare existence check that never throws. Both corrections are
pinned in gate check 12, and the parent re-read the standard
itself to confirm them. That is the shape of work this milestone
is proudest of: the spec was the authority, not the plan, and not
the parent's memory.

The design follows the M95 `Element.style` precedent instead of
the M29 `attributes` snapshot: one live proxy per element, cached
in `__veyra_refs`, the `class` attribute as the only source of
truth. A snapshot would have gone stale the moment `className` or
`setAttribute('class', …)` ran, and the liveness gate (checks 9
and 10, both directions) exists precisely to catch that. The
proxy is a real `JsProxy` with six traps, not a plain object with
methods, because indexed access and iteration have to stay live
too: `list[3]` and `for...of` re-read the attribute on every
access, so a list held across a `className` write never lies.

The one honest deviation is structural, not behavioral: the
methods live on the per-element target, not the shared proto,
because Boa 0.22.0 gives a proxy no public way to reveal its
target — `JsProxy` has `builder`, `from_object`, `revoke`, and
nothing else. So `a.classList.add === b.classList.add` is false,
while `el.classList === el.classList` is true. It is the kind of
deviation that is only observable by comparing function objects
across elements, which no real page does, and it is recorded
rather than hidden — the same instinct that made the builder
record the BiDi `undefined`-in-object finding instead of bending
the engine to the gate: a top-level `undefined` survives BiDi,
but an `undefined`-valued property inside an object result
becomes JSON `null` in the M23 inline serializer, because
serde_json has no `undefined`. That is a pre-existing,
generic limitation, and it now has a name and a follow-up instead
of a workaround in the classList code.

### §3.136. M133 — `firstElementChild`: the smallest DEFERRED item, and the Node proto is the right home

M133 is one accessor — 25 lines in `bindings.rs`, next to `firstChild`.
It is worth recording WHY the Node prototype is the right home, because
the spec says ParentNode (Element + Document) and a reader will ask why
it is not on the Element proto: Veyra's `firstChild` already lives on the
Node proto, `outerHTML` (M129) established the same placement for a
spec-Element-only accessor, and Document gets the accessor the same way
— which is exactly what the spec wants (Document IS a ParentNode). The
accessor is a fresh read every time, so there is no snapshot to go stale
and no cache to invalidate; `appendChild` / `removeChild` / `innerHTML`
rewrites are visible immediately, and the gates pin that liveness on both
drivers. The sibling family (`lastElementChild`, `nextElementSibling`,
`previousElementSibling`) is the same one-liner each — deliberately NOT
bundled: the chain's scope is the named DEFERRED item, and a one-liner
that nobody gated is a one-liner nobody verified.

### §3.137. M134 — one identity string, three readers, `veyra-core` as the only cycle-free home

`navigator.userAgent` is no longer a fourth copy of a string
that already lived in three places. Before M134 the wire UA
(`veyra-net`), the engine config UA (`veyra-core`), and the
CDP `Browser.getVersion` UA (`veyra-devtools`, via the config)
were three literals that happened to agree in shape and
disagreed in value — the wire said `Veyra/0.1 (Veyra Core;
+https://0xfndlabs.my.id)`, getVersion said `Veyra/0.1.0
(Veyra Core/0.1.0)`, and `navigator.userAgent` did not exist
at all. M134 defines `VEYRA_USER_AGENT` once in `veyra-core`
and all three read it. The home is forced by the crate graph:
`veyra-net` depends on `veyra-core`, so the const cannot live
in `veyra-net` without a cycle, and `veyra-core` is the only
crate all three readers already depend on. `platform` follows
the same truth-first rule at the other end: it is derived at
compile time from `std::env::consts::{OS, ARCH}`, never from
a spoofed table, so the value a page reads is the value the
host actually is. Both new accessors are getter-only on the
same `navigator` object `maxTouchPoints` has lived on since
M40 — no new object, no new seam. Worker scope deliberately
excluded: `worker_bindings.rs` builds its own globals and
`navigator` stays absent there (Tier 2).

### §3.138. M135 — `import.meta.resolve` closes over the module URL; `resolve_specifier` is the M136 seam

The module loader already knew how to resolve a specifier —
`resolve_specifier` is the function the link phase itself
calls. `import.meta.resolve` does not reimplement that
knowledge: it is a thin native fn bound per module in
`init_import_meta`, closing over the module's URL and
delegating every call to `resolve_specifier`. That delegation
is the architectural point — it is also the M136 seam:
import maps hook into `resolve_specifier` (or a thin wrapper
around it), never into the native fn, so the binding M135
ships does not change when maps arrive. The closure captures
a plain `Option<String>` and nothing else, under the same
`from_closure` GC-safety invariant as `make_native` (the
third call site in the crate; the doc count is updated).
Resolution stays syntactic by construction: the native fn
has no access to the fetch hook, the network, or any origin
state, so it cannot enforce same-origin even if a future
reader wanted it to — origin enforcement lives in the
loader's fetch path, where it belongs.

### §3.139. M136 — the import map is parsed to absolute URLs at parse time; the resolver stays syntactic

The import map is not a resolver feature — it is a parse-time
table. `ImportMap::parse` takes the map JSON and the document
URL and produces absolute `http(s)` URLs (or `Blocked`) in
document order; `lookup` is then a pure string operation
(exact first, longest prefix second) with no URL object, no
base URL, and no fetch anywhere near it. That separation is
why the M135 seam holds: `resolve_specifier` takes
`Option<&ImportMap>` and consults it at exactly one place —
the bare-specifier fall-through — so `import.meta.resolve`,
the loader's link phase, and dynamic `import()` all see the
same map through the same function, and none of them needed
a change. The map's lifetime is the document's: it is
collected with the scripts, installed on the main runtime
before the run, and cleared with `None` when the document
has no map, so a navigation can never inherit a stale map
and a worker runtime (which never gets `set_import_map`)
never sees one. The one place the design reaches outside
its own crate is the error channel: ignored-map errors join
`ScriptRunOutcome.errors` because `record_script_error` is
`pub(crate)` to `veyra-js` — a deliberate boundary, recorded
in the eval doc, not an oversight.

### §3.140. M137 — the module loader's only origin rule was a six-line gate, and it was the wrong layer

The same-origin check lived in `load_imported_module`, AFTER
`resolve_specifier` had already produced a correct absolute
URL — the resolver never cared about origin, the cache never
cared about origin (keyed by absolute URL), and the fetch
hook never cared about origin. The gate was a policy pasted
onto the one function that had no business enforcing it,
which is why deleting it is the whole milestone: six lines
out, and the loader, the resolver, the cache, and the hook
all work unchanged. The audit's real finding was elsewhere:
entry modules were NEVER gated — `collect_resources` →
batch 1 fetches external scripts with only a MIME gate, so
a cross-origin `<script type="module" src>` loaded before
M137 too. That is not a hole the milestone left; it is a
hole the milestone's gate PROVED, by passing on the old
tree. The lesson for future gates: a check that passes on
the unmodified tree is not a control, it is a discovery —
record it, replace it with a discriminating check, and keep
the discovery in the eval doc. The other load-bearing rule
the audit surfaced is the MIME gate's empty-content-type
arm: an empty media type is allowed only same-origin, so a
cross-origin module served without a content-type is
`BadContentType` — a second origin check that lives in the
resource loader, not the module loader, and that M137
deliberately did NOT touch.

### §3.141. M138 — the CORS check is a pure function, and the binding is its only call site

`cors_check(origin, credentials_include,
response_headers)` takes three plain values and returns a
bool — no Boa, no network, no state. That is the whole
point of putting every CORS rule in `cors.rs`: the
spec's §4.10 core is testable as 11 unit tests with no
runtime at all, and the engine's only CORS decision is
one call in `fetch_binding`, after the hook returns, on
the FINAL response's headers. The binding is the only
place that knows the request's mode, its credentials
mode, and whether the response is cross-origin — so the
binding is the only place the check can live. The
preflight cache gets the same treatment in reverse: its
KEY is exact (origin, URL, credentials flag, method,
sorted unsafe header names), but its PARTITION is the
instance — one `SharedDocState` per document, a
navigation rebuilds the runtime, so entries can never
leak across documents and no partition key is invented.

The architectural debt is the credentials asymmetry, and
it is worth naming precisely because the check itself is
clean. The binding enforces the Allow-Credentials RULE
perfectly, but it cannot enforce the cookie BEHAVIOR:
the client attaches domain-matched cookies
unconditionally, and the `FetchHook` signature carries
no credentials channel — there is no wire in the system
that says "this request is omit". So `include` works
for free (the jar was already attaching cross-origin
cookies) while `omit` is a no-op, and the default
`same-origin` mode leaks cookies cross-origin too. The
check is sound; the plumbing underneath it is not yet
credentials-aware. Fixing that means a credentials
channel to the client — a hook-signature change or a
per-request flag — which is why it is a follow-up, not
a one-line fix. The same shape of debt sits in the
preflight validator, which never consults the preflight
response's `Allow-Origin`: the main response's §4.10
check covers the data, but one extra main request is
sent to a server whose preflight should have failed.

### §3.142. M139 — a follow-up bundle is six small seams, and three of them were about what a check is allowed to assume

The preflight fix is the cleanest shape in the bundle:
M138's debt was not a missing check but a missing CALL —
`cors_check` already existed as a pure function, and the
preflight validator simply never invoked it. One extra
argument (`origin`) and one call close the hole, and the
hole's cost was exactly one extra main request sent to a
server whose preflight should have failed. The lesson
generalizes: when a rule exists as a pure function, every
decision point that the rule governs must call it — a
validator that re-implements half the rule (status +
methods + headers, but not origin) will drift from the
rule it is supposed to enforce.

The import-map fix is the same lesson in the other
direction. The old `lookup` filtered null values out of
the prefix loop before comparing lengths — a filter in
the wrong layer. "Longest match wins" is a rule over ALL
entries; null is a VALUE of the rule (it means failure),
not a reason to skip the entry. Filtering before the
comparison made the longest-match rule unimplementable
for exactly the case the spec cares about. The fix moves
the value check after the length comparison, where it
belongs.

The position fix is a third instance: the position is a
property of the REASON, not of the settlement path. Three
rejection sites built a `JsError` from the same reason
three different ways, and two of them dropped the
position the reason already carried in its `.stack`. One
shared helper (`reason_position`) at all three sites is
the whole fix — and the honest (0,0) for a primitive
reason is a property of the reason (no `.stack`), not of
the path, which is why the same helper returns it without
a special case.

The resolve() correction is the bundle's real lesson, and
it is about the plan, not the engine. The plan assumed a
WebIDL interface (`ImportMeta`) with an arity rule; the
spec builds a plain builtin function, and Veyra's
one-native-fn-per-module pattern IS that shape — the
engine was already spec-shaped and the plan's mental model
was wrong. A plan that asserts a spec claim without
reading the spec section will build a gate for a behavior
that does not exist, and the gate's failure will look like
an engine bug. The correction cost nothing in code and
two pin tests; the wrong premise would have cost a
wrapper, a message change, and two broken M135/M136
gates.

Two smaller patterns worth keeping. First, Boa's
`FunctionObjectBuilder` does not auto-link `.prototype`
for native constructors — the `XMLSerializer` constructor
had instances but no prototype, so `instanceof` threw.
The Event-constructor link is the precedent; every native
constructor needs it, and the engine test that caught it
existed only because the worker install forced a fresh
construction path. Second, `userAgentData` follows the
M134 pattern exactly: host-derived consts, a fresh object
per access via a getter, no spoofing — the truth-first
identity from M134 extends one API at a time, and the
WebIDL arity error on `getHighEntropyValues` is real
because `NavigatorUAData` is a real interface, in
contrast to the `import.meta.resolve` correction above.
Knowing which of two similar-looking APIs has a WebIDL
interface and which does not is the difference between a
correct arity error and an invented one.

### §3.143 — M140: the credentials channel, and the taint that sticks

Two placement lessons. First, the home of a type follows
the seam's gating, not the enforcer's crate: the
`CredentialsMode` enum belongs to whoever must NAME it
from ungated code (`FetchHook` in `veyra-js`), and
`veyra-net` being optional there forces the enum into
`veyra-core` — the plan's `veyra-net` home was unworkable
before a line was written, and the dependency graph, not
taste, decided it. Second, the per-hop rule is a pure
function of (mode, hop, origin, taint) — the ONLY
credentials logic in the milestone, unit-testable with no
runtime — and the taint is fetch history, not hop state:
the plan's 3-arg helper could not express the spec's rule
because the rule is a property of the fetch, not of the
current hop, so the 4th argument exists for a semantic
reason, not a plumbing one.

The live-spec correction pattern is now two for two (M139
item 3, M140 §2.4): when the plan's premise is wrong, the
correction is recorded BEFORE the gate runs and the gate
is written to the spec's answer — the negctl expectation
moves with it (4/9 → 3/9), and the old tree failing the
new check is the gate working, not a regression. And the
M121 lesson re-learned the hard way by the builder:
editing beside a live battery poisons the run even for a
dead-field fix — kill it, restart from scratch, and say
so on the record. The honest record is what lets the
parent's independent tallies confirm the builder's
numbers instead of inheriting their doubt.

### §3.144 — M141: events are not commands, and the timer that proved it

Two lessons, both about where time lives. First, a server that
forwards events only as a side effect of command processing starves
idle clients — and the fix is a loop arm, not a spawned task. The
tempting shape (a forwarder task writing to the shared sink) would
race the pump and break the two ordering rules the pump exists to
enforce: M64 deferred-flush-first and the `browsingContext.create`
events-first rule. CDP already had the answer in its own main loop —
an `events_rx.recv()` arm in `run_connection` — and the BiDi loop
needed the same arm, in the same place, with the same mapping and
filter as the drain path. The tripwire is the honest part of the fix:
a `Lagged` reception is counted and shouted on stderr instead of
silently dropped, and the cap stays 64 because nothing measured says
otherwise.

Second, the reproducer was a timer, not load — and the dead ends
explain why. Load cannot separate the event from its drain: the
evaluate and its drain are serialized on the engine thread, so load
delays both together and the event is always in the channel before the
drain runs. Only an event born on an engine idle tick AFTER the
triggering command's response — a `setTimeout(..., 50)` creating the
worker — separates the two, and then the poll duration is irrelevant:
5 s or 10 s, the event never arrives, because nothing sends a command.
That is why lengthening the poll never helped, and why the gate's
built-in discriminator matters: one dummy command after the verdict
distinguishes "the event was stuck" from "the worker is broken", the
M139 raw discriminator promoted into a permanent gate feature. And a
smaller lesson from the parent's own correction: a header comment that
contradicts its own fixture is a defect — the comment said 100 ms
fixture delay, the fixture had none, and the code was right while the
comment was wrong. Read the code, not the comment.

### §3.145 — M142: the check belongs next to the headers, and the spec corrects the plan again

Two lessons. First, the seam: when the check needs two things that live in
two places (the headers in the engine closure, the mode in the loader), thread
the SMALL one (the mode, one enum) to where the BIG one (the headers) already
lives — don't thread the headers to the loader. (B) hook-carries-mode puts the
check next to the response, reuses the M140 channel for free (`Origin` +
cookies ride the same mode), and keeps one check site per path. The
alternative (A) would have moved the check into the loader and still needed
the mode threaded for the fetch — two mechanisms for one decision.

Second, the plan was wrong about redirects, and the live spec corrected it for
the third milestone running (M139 item 3, M140 §2.4, now M142 §2.5). "Check
the final response" sounds right and is wrong: Fetch runs the CORS check
inside HTTP fetch, and HTTP-redirect fetch re-runs main fetch per hop, so
every hop's response is checked — including the 3xx that carries the
`Location`. A redirect chain whose FIRST hop lacks ACAO fails even when the
final destination sends it correctly. The implementation mirrors the spec's
shape exactly: walk the hops in order, sticky taint, check each tainted hop.
And the module-map key is the same kind of correction-by-reading: (URL,
type), never mode — the URL-only cache the audit worried about was already
spec-correct, and no code was written to "fix" it. Read the spec before the
code, and let the spec win when they disagree — three for three now.

A smaller lesson, from the gate corrections: three pre-existing gates broke
not because the engine regressed but because their fixtures assumed the
pre-CORS world (no ACAO served, the wrong tab evaluated). A gate whose fixture
doesn't serve ACAO can no longer tell "the import works" from "the import was
refused" — the fixture is part of the assertion. When a behavior change lands,
the fixtures of the OLD gates are part of the change surface: diagnose to
ground truth with a minimal repro before touching any gate, and prove the
correction preserves meaning by running the corrected gate on the OLD binary.

### §3.146 — M143: an engine test proves the mechanism; only a gate proves the behavior

M142's worker proof was an engine test: a real worker runtime through the
shared seam. That proves the mechanism exists. It does not prove the deny
happens over the wire, on either driver, when a real page does it. M143's
check 16 is the difference between "the seam works" and "the behavior
holds": the same import, refused, asserted end to end in both gate
scripts. The lesson generalizes: engine tests are for mechanisms, gate
checks are for observable protocol behavior — when a milestone's claim is
about what a driver sees, the proof must be a gate check, and an engine
test is only the rehearsal.

Two disciplines made the check trustworthy. First, repro before gate: the
deny was proven with a minimal repro before check 16 was written, so the
gate cannot be vacuous — it asserts a refusal that was already observed.
Second, the negative control must fail in exactly the designed way: on the
M141 binary the worker import loads (`noacao-ok`), so the check
discriminates old from new. A new gate check that passes on the old tree
is not a check.

And the quiet lesson: a gate-only milestone still runs the whole battery.
M143 changed zero engine code, and the full suite ran anyway — battery,
regressions, raw, Gate 3, probes, jscompat — because the tripwire's job
is to catch what the milestone didn't intend. Delta +0 everywhere is the
expected result for gate-only work, not a skipped verification.

### §3.147 — M144: the plan is a hypothesis; the live spec is the arbiter — and a fix with no observable is still a fix

Two lessons from the same bundle, both about honesty in the face of
a wrong premise.

First, the plan was wrong twice and the spec corrected it both
times — and that is the system working, not failing. The item-2
premise ("post-cross-origin-hop `Origin: null`") was written from
memory and stated with confidence; the live Fetch Standard says
the opposite direction (§3.2 step 3: the serialized origin is
appended on every hop once tainted). This is now the third
correction of its kind in the CORS arc (M139 item 3, M140 §2.4,
M142 §2.5), and the rule it keeps proving is the same: the
builder reads the live spec before engine code, the parent reads
it again independently, and the correction goes on the record the
moment the text overturns the plan. A plan that cannot be
corrected by evidence is not a plan — it is a superstition.

Second, item 1 is the milestone's quietest decision and its most
honest one. A fix with no protocol-visible observable (the entry
both-bad error order) gets an engine fix and an engine test and
NO gate check — not because the gate was too hard, but because
the parent verified by code read that no such observable exists.
Writing a gate that cannot distinguish its own outcomes would
have been theater: green on both trees, proving nothing. The
negctl discipline cuts both ways — a check that cannot fail on
the old tree is not a check. The same discipline, inverted,
produced gate (g) of the coming M145: the A→B→B' chain exists
precisely because it CAN fail, and fails exactly the naive
implementation.

And a design pattern worth naming for M145: the strip condition
is a per-hop origin PAIR, not a sticky flag. `tainted` answers
"was any earlier hop cross-origin"; step 13 asks "did THIS hop
change origin". Those are different questions, and the
counterexample (A→B→B', same origin as B) separates them
cleanly. When the next rule needs a trigger, check which question
it is actually asking before reaching for the flag that happens
to be nearby.

### §3.148 — M145: the right question, not the nearby flag

M145's fix is small — one loop, one latched bit — and its lesson is
about which question a rule is actually asking. The tempting
implementation conditions the strip on the M140 `tainted` flag: it is
right there, it already tracks cross-origin-ness, and it gives the
right answer on every two-hop chain. It is wrong on the third hop.
A→B→B' is the chain that separates "was any earlier hop
cross-origin" from "did THIS hop change origin", and the spec asks
the second question. The (g) trap gate exists because the naive
implementation passes everything else: a gate that cannot fail the
wrong implementation is not a gate, and a trap that the wrong
implementation passes is not a trap.

And the single nodefault failure is the honest kind of flake: a test
whose own comment admits it passes in full-suite runs only because
probe counters are process-wide. It failed once, passed on the
builder's tree, passed in M144, and passed three standalone re-runs.
The record keeps both numbers — 1706/1 as-run and 1707/0 effective —
because the as-run number is what happened and the effective number
is what it means. Hiding either would be the dishonest move.

### §3.149 — M146: a broadcast pause needs a global answer, not a per-connection one

The CDP server broadcasts every target event to every connection, and each connection runs the event arm against its own session list. For request pauses that shape is harmless: the `FetchPaused` arm never auto-continues, so a connection without a matching session simply does nothing and the connection that owns the session emits. The `AuthPaused` arm was the one exception — it auto-continued when its own list had no match — and the moment a second connection existed with a different flag, that exception became a race: Playwright's connection answered a pause nobody asked it to answer, and the raw session's real answer was dropped into a consumed channel while the client still got `{}`. The fix does not change the broadcast shape; it changes the question the fail-open asks, from "does this connection have a match" to "does any CDP session anywhere have auth armed", via a refcount on the shared `ServerState`. The lesson generalizes: any per-connection fail-open on a broadcast event is a race waiting for a second connection. The same shape is now a known open question in `veyra both` mode, where the BiDi server's auto-continue can race a CDP auth answer across servers — and the reason the fix stayed in the CDP server is that the actor's refcount is shared with BiDi, so an actor-side gate would have starved the other protocol. Two plan premises died on contact with live text and live drivers in this milestone — `Fetch.authRequired` has no `response` field, and `newCDPSession` needs a `Target` method Veyra does not have — and both were corrected before code, which is the process working, not failing.

### §3.150 — M147: five unrelated gaps, three dead plan premises — the plan is a hypothesis, the vendored code and the live spec are the evidence

M147 bundled five gaps with no shared seam — `@supports`, windows-1252, a CDP timezone override, clipboard, media surface — and the milestone's real work was not the five implementations but the three plan premises that died on contact with evidence. The `TimeZoneProvider` seam is the sharpest: the plan named a seam from the API's name and its documentation, and the vendored Boa source said the seam does not touch `Date` at all — `Date` calls one host-hook function and nothing else, and the provider serves only Intl/Temporal. A plan premise about a dependency's behavior is worthless until checked against that dependency's actual call sites; the fix was to read the vendored code first and pick the seam the code actually uses, which also removed a dependency the plan had pre-approved. The `networkState` swap is the same lesson one level down: the plan asserted a name mapping from memory, the HTML Standard said the opposite, and the gate — written from the spec, not the plan — was right. And the timezone negative control is the third: a control that measures the system zone is only a control when the system zone differs from the zone under test, and the parent's `TZ=Asia/Jakarta` shell made three Jakarta checks pass vacuously on the old tree — the gate was still sound because the New York checks carried the discrimination, but the environment is part of the gate's design, not an accident of where it runs. Three premises, three different sources of truth (vendored code, live spec, shell environment), all corrected on the record before they could cost a build.

### §3.151 — M148: one arm, three fixes, and the root session Playwright actually needs

M148 added `Target.attachToBrowserTarget` to the CDP server — one match arm in `server.rs` that reuses `new_session(None)`, returning `{sessionId}` for a browser-level session with no target and no execution context. Playwright's `browser.newBrowserCDPSession()` sends it directly, and `context.newCDPSession(page)` needs it first: the root session is created lazily via `createBrowserSession()`, which sends this method before `attachToTarget(page targetId)` ever runs — the repro proved both calls fail without it. Two latent defects in the same file were fixed in the same milestone because the gate could finally observe them: detaching a browser session announced a bogus `Runtime.executionContextDestroyed` (every session gets a fresh `context_id` at construction, but a browser attach never announces a context), now guarded by `target_id.is_some()`; and the browser entry in `Target.getTargets` reported `attached: false` while a browser session existed, now computed live. Discovery events (`targetCreated`/`targetDestroyed`/`targetInfoChanged`) are now duplicated with a `sessionId` tag for every browser session in addition to the plain broadcast, because Playwright routes browser-session messages by sessionId; `attachedToTarget` and `executionContextCreated` are deliberately not duplicated. CDP 83 → 84 methods; zero engine change; gate 9/9, negctl 1/9.

### §3.152 — M149: the Puppeteer pin moves to 25.19.0 without touching the engine

The BiDi test-client pin is now puppeteer-core 25.19.0 (exact), up from 25.18.1, in the single package.json that owns it; the lockfile and installed node_modules agree. The only 25.19.0 change with a Veyra surface is the new `Target.close()` API, which maps to methods Veyra already implements (`Target.closeTarget` on CDP, `browsingContext.close` on BiDi) and is now pinned by one assertion in the existing contexts gate. Everything else in the release is inert here: the BidiOverCdp connection-close fix (the gates connect BiDi directly), the accessibility iframe-snapshot fix (no accessibility tree), and the browser rolls (puppeteer-core launches no browser; Veyra is the browser). No engine code changed — the build reproduces the M148 binary byte-for-byte — and every suite matches the M148 parent anchors exactly, including a clean 179/179 regressions run. The new pin also pulls devtools-protocol 0.0.1724436 into the BiDi client's node_modules; the Target domain of its bundled protocol JSON is identical to 0.0.1717327, so no protocol-text citation changes.

### §3.153 — M150: the gates stop using raw WebSockets — except where the driver hides the error code

The M146/M147 CDP gates no longer need their raw-WebSocket workaround (`GET /json/list` → `webSocketDebuggerUrl`) now that M148's `Target.attachToBrowserTarget` makes Playwright's `context.newCDPSession(page)` work. `playwright-network-auth.mjs` is fully rewritten onto `newCDPSession` (8/8, same failing set on the pre-fix binary); `playwright-timezone-cdp.mjs` is a hybrid — its 12 observable checks run over `newCDPSession`, while its 3 error checks keep a minimal raw session for page A only. The reason is a driver property, verified, not a Veyra gap: Playwright's `CDPSession.send` rejects with `Protocol error (<method>): <message>` and never copies the numeric JSON-RPC error code onto the thrown error, so the `-32602` assertions in the timezone error checks are unexpressible through a Playwright session — only the raw client, which builds the rejection from the error object, can see the code. Any future gate that must assert a CDP error code needs raw WS. Two mechanics recorded along the way: a session adapter's `close()` must swallow `detach()` rejections (`browser.close()` can race it into an unhandled rejection), and an orphan server must be reaped (`pgrep -x veyra`) before any binary swap (`ETXTBSY`). No engine code changed; every suite matches the M149 parent anchors exactly.

### §3.154 — M151: CORS Tier 3 — opaque no-cors and cross-origin XHR

`fetch()` mode `no-cors` is now real: the init parse accepts it, enforces the construction rules (safelisted method only, `redirect` must be `"follow"`, the `request-no-cors` guard sanitizes headers as a (name, value) predicate), and `make_response` gains a third tainting arm — `ResponseTainting::Opaque` (type `"opaque"`, status 0, empty headers, empty body, empty URL) beside `Basic` and `Cors(bool)`; same-origin no-cors is `Basic`, cross-origin is `Opaque`, and no CORS check runs on an opaque response. XHR's same-origin gate is replaced by a real CORS flow in `send()`: `strip_forbidden_headers`, then the shared `maybe_preflight` (same cache as `fetch()`), then the hook, then `cors_check` on the final response, then the stored headers are replaced with `filter_response_headers(...)` — the getters read the filtered list with zero delivery-code changes, and any failure is an `Err` that the delivery job turns into the old rejection shape. The preflight orchestration lives in one place (`cors.rs::maybe_preflight`); `FetchHook` keeps its five-parameter shape. Three `cors.rs` helpers were corrected against live Fetch §2.2.2 text: the unsafe-byte set now includes the 13 punctuation bytes, `Accept-Language` shares the `Content-Language` byte-set check, and a value longer than 128 bytes is never safelisted. One RefCell lesson: a `match` scrutinee's temporaries live for the whole match, so the hook must be cloned into an owned binding before the `match` or the cross-origin arm's cache borrow panics. The M144 §5.3 follow-up (plumb the real `init.mode` through the hook) stays open — the extraction does not fix it, and its citation is unlocatable verbatim.

### §3.155 — M152: `Response.redirected`, `Response.clone()`, XHR forbidden-header step 5

`FetchResult` gains `pub redirected: bool` (`runtime.rs:188`), populated at the one real construction site — the engine hook closure in `lib.rs:1633` — from `!api.redirects.is_empty()`; the four other literals (`runtime.rs` ×4, `cors.rs` ×2, preflight constructors) are all `false`, and the new field forced that audit. `make_response` threads the bool through the Basic/Cors arms and hard-codes `false` for Opaque (Fetch §2.2.6: an opaque filtered response has URL list « »). `Response.clone()` is a zero-arity method on `__response_proto` next to `text`/`json`; it and `make_response` share `build_response_object(body, status, url, response_type, redirected, headers, ctx, state)` (`bindings.rs:4869`), with the response state now stored natively in an extended `ResponseData` (status, url, response_type, redirected, headers) so the clone never re-reads JS properties. No `bodyUsed`/body-disturbed tracking was added — `text()`/`json()` read without consuming, so a body is re-readable forever and `clone()` never throws for a used body (pre-existing M83 behavior, documented deviation). XHR `setRequestHeader` adds the forbidden-name check (`xhr_bindings.rs:620`) after the `is_valid_token`/invalid-value checks and before the store, using the already-existing `is_forbidden_header_name` (re-verified against live Fetch §2.2.2: 21 fixed names + `Proxy-`/`Sec-` prefixes, case-insensitive, including `Set-Cookie`); the send-time `strip_forbidden_headers` is kept untouched as defense-in-depth. M144 §5.3 needed no code: the Request constructor sets credentials mode from `init` only, and the hook already receives `credentials_mode`. One gate subtlety worth keeping: a cache-hit `HttpResponse` carries empty hops, so `redirected` reads `false` on cache hits even when the original fetch redirected — the gate uses a fresh redirect chain per check.

### §3.156 — M153: the accessibility tree — `ax.rs` + the CDP Accessibility domain

New module `crates/veyra-engine-api/src/ax.rs` (~1100 lines + 30 hermetic unit tests): `build_ax_tree(document_root, ctx)` over an `AxContext` trait (`style_for` / `backend_id_for` / `focused`) so the builder is testable against hand-built DOM trees; `Engine` implements it with `computed_style_for` (cached lookup), `dom_registry.id_for`, and the new `BoaRuntime::active_element_node()` accessor. The only other engine-api changes are two one-word visibility lifts in `dom.rs` (`dom_document` / `dom_resolve_target` → `pub(crate)`) and `mod ax;` in `lib.rs`. The tree is a flat `Vec<AxNode>` with indices for parent/children and a `dropped` flag for pruned nodes; `to_json` emits the Chrome-shaped node (`nodeId` / `backendDOMNodeId` / `role` / `name` / `description` / `value` / `properties` / `ignored` / `ignoredReasons` / `parentId` / `childIds`). Engine entry points: `ax_get_full_tree(depth)`, `ax_get_partial_tree(ids, fetch_relatives)`, `ax_get_root_node()`, `ax_get_node_and_ancestors(ids)`, `ax_get_child_nodes(ax_id)`, `ax_query_tree(ids, name, role)`.

Server wiring (`crates/veyra-devtools`): `Session.ax_enabled: bool` (default false) + `require_ax_enabled` returning -32602 with Veyra's own message, enforced for the three methods the live protocol text says require it; the other three query methods are one-shot. Eight dispatch arms in `server.rs` following the DOM arms; `actor.rs` gains six `EngineCommand` variants + six async methods + six dispatch arms on the `DomDescribeNode` pattern (`switch_to_tab` → engine call → `reply.send`). `enable`/`disable` touch only the session flag (no engine call); `getPartialAXTree` parses ids with a new `ax_ids` helper (no "exactly one" requirement — no ids = the document root); `queryAXTree` / `getAXNodeAndAncestors` reuse `dom_ids` (exactly one required). No events are emitted in Tier 1; `bidi_nodes.rs` is untouched (the BiDi locator stays rejected). The gate (`playwright-ax-tree.mjs`, CDP-only, 37 named checks → 44 log entries) also cross-checks `page.ariaSnapshot()` on the same fixture — the in-page oracle must agree with the engine tree node-for-node.

### §3.157 — M154: table-structure + label IDL in `bindings.rs` — pure tree walks, snapshot arrays

All of M154 lives in `crates/veyra-js/src/bindings.rs`, dispatched by the `match ctor` in `build_html_tag_proto` (:2380): new arms for the four table constructors + `HTMLLabelElement`, a shared `.labels` arm for the four non-input labelable constructors, and `.labels` appended to the existing `HTMLInputElement` / `HTMLTextAreaElement` / `HTMLSelectElement` arms. The helpers (:2993-3173) are pure tree walks over `NodeRef` using the already-imported `veyra_dom` traversal API (`descendants_inclusive`, `parent_node`): `table_rows` applies the WHATWG filter — a `tr` counts only when its nearest table ancestor is the target table (walk up via `parent_node`; the first table hit must be the target) — so nested-table rows are excluded from the outer table's `rows`, and `row_index` inherits the filter for free by resolving the nearest table first. `label_control` is first labelable descendant in tree order, else the first labelable element in the tree whose `id` equals `htmlFor`; `labels_of` is every `<label>` in the tree whose computed control IS the element (pointer equality). All getters return fresh plain JS arrays via `wrap_node_list` (`define_accessor` over `native_fn` getters) — Veyra has no `NodeList` / `HTMLCollection`, so a re-read reflects the new tree while mutating the returned array touches nothing. The `htmlFor` setter mirrors the `input.type` setter pattern: updates the `for` attribute, `mark_mutated`, one `MutationEvent::Attributes` record on change. `is_labelable` reuses `input_type_of` for the hidden-input check. No engine API was needed: `label.control`'s id lookup uses the existing `descendants_inclusive` traversal. The four new constructors are rows in the constructor table (:2295-2334) only — `meter` / `progress` / `output` have no value IDL beyond existence. Gate scripts: `playwright-table-label-idl.mjs` (30 checks: table 1–15, label 16–27, oracle 28–30 — the oracle reuses `page.ariaSnapshot()` as the independent check that the `<th>` crash is gone) and `puppeteer-table-label-idl.mjs` (27 checks, no oracle).

### §3.158 — M155: `userContext` rides in the `TargetEvent` (actor resolves, converter stamps, never async)

The BiDi event forwarder is sync (`target_event_to_bidi_events`, `network_bidi_events`) and must stay sync (M141: never await an actor round-trip inside event conversion), so the owning user-context id travels inside the event data: ten `TargetEvent` variants in `crates/veyra-devtools/src/actor.rs` gain `browser_context_id: String` (the `WorkerCreated` precedent — `String`, not `Option`; `"default"` when the target has no named context). The id is resolved at the actor via `browser_context_id_for(engine, target_id)` (`target_info_for(...).browser_context_id.unwrap_or("default")`) and threaded through the broadcast helpers (`broadcast_navigation_started` / `broadcast_navigation_committed` gain the parameter; `broadcast_navigation_burst` and `broadcast_network_events` resolve once internally) and captured at hook-install time in the `move` closures (`navigate_on_tab_with`, `install_network_live_hook`, `install_interception_hook`) — never resolved inside a closure, so it cannot go stale (the tab exists at install time in every case). In `crates/veyra-bidi/src/dispatch.rs` the converter destructures the field and stamps `"userContext"` into each payload; `realm_info_for` takes the one-liner from `context_info`; `realm_info_for_worker` is deliberately unchanged (live spec: `DedicatedWorkerRealmInfo` has no such field). The `create` result reads the created target's own id. The gate (`puppeteer-user-context.mjs`) drives the raw WebSocket — Puppeteer 25.19.0 cannot surface the field — and asserts the exact minted id (`ctx-N`), with a two-tab discrimination check so a hardcoded `"default"` fails.

### §3.159 — M156: `in_table` arms reset the insertion mode instead of hard-setting `InBody`

Both `in_table` arms in `crates/veyra-html/src/tree_builder.rs` now call `reset_insertion_mode()` (:937) instead of assigning `Mode::InBody`. The end-tag arm (`</table>`) pops until `table` and resets with no reprocess; the start-tag arm (nested `<table>`) resets BEFORE reprocessing the token in the new mode, so a nested table inside a cell re-enters `InTable` via the reset and the outer cell/row stay on the stack. `reset_insertion_mode` walks the open-element stack from the top and returns the mode the stack implies (`InCell` when the top is an outer `td`, `InBody` when the stack is just `html`/`body` — which is why the stray-`<table>` shape cannot discriminate the arms). `pop_until` uses `rposition`, so the innermost table is the one popped; foster parenting (`in_table_context`, :730) is untouched and still correct. The fix is two call sites, zero new state, zero new modes — the `frameset` arm's `InBody` assignment is a separate, real deviation: there is no `InFrameset` mode in the enum at all, so it stays as a named follow-up, not a silent half-fix.

### §3.160 — M157: table mutation methods over the M154 getters

Twelve methods in `crates/veyra-js/src/bindings.rs`, zero engine changes: `HTMLTableElement` `createCaption`/`deleteCaption`/`createTHead`/`deleteTHead`/`createTFoot`/`deleteTFoot`/`createTBody`/`insertRow`/`deleteRow`, section `insertRow`/`deleteRow`, row `insertCell`/`deleteCell`. The core is pure Rust helpers over `NodeRef` (`table_insert_row`, `table_delete_row`, `section_insert_row`, `section_delete_row`, `row_insert_cell`, `row_delete_cell`, `table_first_or_create` with the `caption_anchor`/`thead_anchor`/`end_anchor` anchors, `table_create_tbody`, `table_delete_first`), so unit tests exercise the WHATWG algorithms directly and the binding closures only coerce arguments (`arg_index`: missing/`undefined` → -1, else ToNumber + truncate; `arg_required_index`: missing → `TypeError`), map errors, and emit one `ChildList` record via `record_table_change` (`TableChange::{Inserted, Removed, None}`, siblings after insertion / before removal — the `appendChild`/`removeChild` shape) plus `mark_mutated`. Placement rules follow the live WHATWG text literally: `createTHead` inserts before the first element child that is neither `caption` nor `colgroup`; `createTFoot` at the end; `createTBody` ALWAYS creates, after the LAST `tbody` (so with a `tfoot` after the bodies it lands BEFORE the `tfoot`); `insertRow` step 3 (empty table, no `tbody`) appends the `tr` to a detached `tbody` first — unobservable — and the single record is the `tbody` append; `insertCell` always creates `td`, never `th`. `IndexSizeError` is `throw_named` (a named `Error`, not a `DOMException` — none exists yet); hierarchy failures map to `TypeError` via `dom_err`, same as `appendChild`. The getters keep returning fresh snapshot arrays — a re-read reflects the new tree; liveness is M158.

### §3.161 — M158: live collections via `JsProxy` over the M154 getters

New module `crates/veyra-js/src/collection_bindings.rs` (~1,050 lines incl. 11 unit tests) + wiring in `bindings.rs` + `lib.rs`, zero engine changes outside `veyra-js`: every collection accessor now returns a live `JsProxy` (the M132 classList precedent — the same six traps; trap data = `HostState` + root `NodeRef` + `CollectionFilter` + kind + `iterable` flag) instead of a fresh snapshot array. Every trap and method re-runs the Rust filter helper against the live tree at call time, so a held reference follows mutations (`table.rows` held before `insertRow()` grows). The six filter helpers (`table_rows`, `section_rows`, `row_cells`, `labels_of`, `options_of`, `elements_by_classes`, `get_elements_by_tag_name`, element children) already existed — six went private → `pub(crate)`. `[SameObject]` caching per (node, accessor) in `__veyra_refs` (`__coll_<accessor>_<ptr>`) for the attribute getters; method calls return a fresh proxy per call. `length` is a getter-only accessor, `item(index)` returns null when absent, indexed access and `namedItem(name)` (ID first, else `name`, tree order; also `coll[name]`) follow the spec; `querySelectorAll` returns a `NodeList` with a `Static` filter — a frozen snapshot, correct per spec. The follow-up corrected the original M158's IDL misread: `HTMLCollection` IS iterable (WebIDL §3.7.9 step 1 — `item` is an indexed property getter, so `@@iterator` installs with no `iterable<>` declaration; the follow-up flipped the flag at all 11 `HTMLCollection` sites), while `entries`/`keys`/`values`/`forEach` exist only on `NodeList` (step 1.2 — the follow-up installed them; they were absent before). Boa 0.22.0 exposes no public proxy-target accessor, so — as with classList — the members live on the per-collection target, not the (empty) protos: `a.rows.item === b.rows.item` is false, and the `Runtime.getProperties` chain walk cannot see proto members (§5). `Array.isArray(coll) === false`; `returnByValue` on a collection is handle-only (the serializer only accepts arrays and plain objects), pinned by gate check 20.

### §3.162 — M159: `meter` / `progress` / `output` value IDL over the M154 constructors

Two files in `veyra-js`, zero engine changes. `bindings.rs` carries all the IDL logic: the shared M154 constructor arm (which installed only `.labels`) is split per constructor, each arm calling its own installer plus the existing `install_labels_accessor`, so `HTMLButtonElement` keeps the old arm untouched. The six gauge points come from `meter_values`, which follows the live HTML Standard §4.10.14 "user agent requirements" evaluation order literally (minimum = `min` else 0; maximum = `max` else 1, and IS the minimum when the candidate is below it; actual = `value` else 0, clamped; low/high with the same clamp-and-floor rules; optimum = `optimum` else the midpoint, clamped). `progress_values` follows §4.10.13 (maximum = parsed `max` when > 0 else 1.0; determinate = a `value` attribute exists at all, so empty `value=""` is determinate with current 0). The eight doubles share one installer (`install_double_attr`): the getter returns the computed point, the setter stores `format_js_number(value)` — the ECMAScript `Number::toString` spelling — in the content attribute. `parse_html_float` implements the HTML float-parsing rules (ASCII-whitespace trim, `Infinity` accepted, `NaN`/`inf` spellings rejected). The output dirty flag needs per-node state that outlives a call, so it lives in `runtime.rs`: `OutputState { value_mode: bool, default_value: String }` in `SharedDocState.output_state`, keyed by node `Rc` pointer — setting `value` flips value mode on and freezes the then-current default value; setting `defaultValue` replaces the descendant text (and, in value mode, the frozen default). Missing double argument → `TypeError` (WebIDL required argument, the M158 `item()` precedent). No rendering: the values are IDL-only, `<meter>`/`<progress>` paint is a separate milestone.

### §3.163 — M160: synchronous history fold in the binding, index threaded through the engine

The History API's synchronous half lives in `veyra-js`, the engine stays the source of truth. `SharedDocState` gains `history_index: Cell<usize>` next to `history_length` (init 0), because `history.length` alone cannot express "where am I" after a push that truncates forward entries. The pure helper `fold_history_action(len, index, push)` computes the fold: push → `(index + 2, index + 1)`, replace → `(len, index)`. `push_or_replace_state` in `bindings.rs` applies it immediately after queueing the `HistoryAction`: `history_length` / `history_index` from the helper, `history_state` from the cloned state, `document_url` from the resolved URL (only when a URL was given). The drain is untouched in ordering and still overwrites the cells with the engine's final values, so a sync fold can never disagree with the engine for long — and traversal is deliberately NOT folded (the binding has no traversal to fold; `back()` / `forward()` / `go()` stay async, and an evaluate that queues one loses its return value because the drain rebuilds the runtime before the reply is delivered — pre-existing, §4.2). The engine side threads the index through `install_runtime_hooks` (both call sites compute it from `tab.history.current_index()`) and maintains it at the fragment-navigation site and in the PushState / ReplaceState / Traverse drain arms, mirroring exactly where `history_length` is maintained. The `set_history_length` doc comment is corrected: the length now also changes synchronously inside `pushState` / `replaceState`, not only on navigation.

### §3.164 — M161: `document.write` Tier 1 — queued rewrite drained after the script, CDP `Page.setDocumentContent`

Chain item 5 of 25. `document.write` / `open` / `writeln` / `close` now exist on `Document` (`crates/veyra-js/src/bindings.rs`, `build_document_proto`). The state lives in `DocumentWriteState` (`crates/veyra-js/src/runtime.rs`): a buffer, a parser-active flag, and one queued rewrite `(url, html)`, held as `SharedDocState.write_state` (one `Rc` per tab, shared by all realms). `open()` is state-only — it clears the buffer, sets the flag, and sets `readyState` to `"loading"`; it does NOT clear the DOM. `write()` appends (ToString per argument, joined) and implicit-opens when no parser is active; `writeln()` appends U+000A. `close()` is a no-op without a parser; otherwise it queues the rewrite and clears the flag. The drain in `after_js_for_in_realm` (`crates/veyra-engine-api/src/lib.rs`) applies the rewrite LAST, after history/submit/navigate, single-take: `switch_to_tab` + `begin_navigation(&url)` (mints the loader id — without it there is no `LoadFired` burst and `page.setContent` hangs) + `load_html_no_push` (replace, no history push, URL unchanged). Scripts in the written content execute (a conscious choice — Playwright's `setContent` usage needs it; the spec permits either). The new document is visible only in the NEXT evaluate, not synchronously mid-script: a synchronous re-parse would destroy the running BoaRuntime (documented deviation, pinned by gate check 10). Two supporting fixes the plan's audit missed: `console.debug` did not exist at all — it is now a real `ConsoleLevel::Debug`, mapped to `"debug"` in the CDP protocol, the BiDi `log.entryAdded` converter, and js-eval printing (Playwright's `setContent` evaluates `console.debug(tag)` and its tag matcher requires type `"debug"`); and `setup_js_for` now preserves the old runtime's console log before `release_document()` clears it and restores it into the new runtime (a pre-existing M21 hole — `script_errors` are deliberately NOT preserved). The CDP arm `Page.setDocumentContent` (`crates/veyra-devtools/src/server.rs`, after `Page.reload`; params `{frameId, html}`, missing `html` → `-32602`, reply `{}`) calls the same engine primitive through `Engine::set_document_content_with_loader` (public, mirrors `reload_with_loader`) via `EngineCommand::SetDocumentContent` in the actor. Playwright's `setContent` never calls this method (0 occurrences in Playwright 1.65.0's `coreBundle.js` — it evaluates `document.open(); document.write(); document.close()`); Puppeteer-CDP is the client that uses it, and it is tested by the raw-WS gate script. CDP 91 → 92 methods, 16 domains. Tier 2 (write DURING parse) is not implemented — the batch parser cannot interleave parsing and script execution.


### §3.165 — M162: form ownership is one function; form getters are wrap-time own accessors

Chain item 6 of 25. `owner_form` (`crates/veyra-js/src/form.rs`) is the single source of truth for form ownership: listed-only guard, then `form="id"` resolution (first tree-order element with a matching `id`, only if it is a `<form>`, only when the element is connected with `Document` as root), then the nearest ancestor `<form>`, else null. `form_controls` no longer walks descendants — it owner-matches over the submittable set (`input`/`select`/`textarea`/`button`), so submission, the default button, implicit submission, reset and `FormData` all agree by construction; `listed_elements` is the listed set minus `input type=image`. The past names map lives in `SharedDocState.past_form_names` (`crates/veyra-js/src/runtime.rs`): key `(form pointer, name)` → node, shared by main and sandbox realms, surviving `release_document()`; entries are lazily validated (the node must still be in the form's tree AND still owned by that form). Named resolution (`resolve_form_named`) is listed matches → descendant `img`s → past names; one match returns the element (and records into the past names map), several return a live `RadioNodeList` (`crates/veyra-js/src/collection_bindings.rs`, new `CollectionKind::HtmlFormControlsCollection` + `RadioNodeList`, kind-aware named resolution in all five proxy traps). The DOM-clobbering fallback is own accessors installed once at wrap time (`bindings.rs`, `install_form_index_and_named_accessors`, hooked in `wrap_node`): one getter per index `0..len-1` and per `id`/`name` present at wrap, each re-running the full live algorithm on every read — so renames, moves and removals stay correct while the KEY SET is a snapshot (D2: names/indices added after the first wrap have no accessor; `form.elements` stays live and correct). An own accessor shadows the prototype accessor for both `form.method` and `form["method"]` — they are the same [[Get]] — so clobbering works for wrap-time names in both syntaxes (gate check 10); the code comment claiming dot-access clobbering stays a deviation is wrong and is a recorded follow-up to fix. Reflections (`set_reflected_attribute`) follow the spec rule: an empty set REMOVES the attribute, with a MutationObserver attributes record. `document.forms` is a `cached_collection` over `ByTagName("form")` with `[SameObject]`; `form.elements` the same over the `FormElements` filter. No parser changes, no CDP methods added.

### §3.166 — M163: AX events are per-session addressed, diffed, and split by urgency

Chain item 7 of 25. Two CDP Accessibility events now exist. `loadComplete` fires on navigation: the `LoadFired` arm records the target in `Connection.pending_ax_load` (and clears `ax_requested`); a post-step `ax_load_complete` fetches the root via actor `ax_get_root_node` and emits per-session addressed — the root is deliberately NOT carried by the event itself, because carrying it split the navigation burst and made Playwright see "Execution context was destroyed" (Defect A, bisect-proven: the delay is the trigger). `nodesUpdated` fires after mutating commands: a post-step `ax_nodes_updated` drains a dedicated mutation-log cursor (`SharedDocState::ax_drain_mutation_count`, keyed `u64::MAX`, never consuming observer cursors), rebuilds the full tree, diffs by backend DOM id against the per-session `ax_requested` map (recorded from all 6 query-method responses, cleared on navigation), and emits changed nodes as dispatch extras — removals are not emitted; the parent is emitted with updated children. **D1 (mandated)**: `ax_id = backend_dom_node_id.to_string()` — stable per DOM node within a document; the old per-build counter could hand out an id that later resolved to a different node. The load-event delivery ordering is the hard-won part: the original post-reply drain bundled `LoadFired` into the navigate response's `extra`, so a client attaching its listener after `await send('Page.navigate')` resolved missed the event (real regression, `cdp-media-query` 4/9 vs M162 8/8). The shipped shape splits the trio by urgency in `stash_trio`: `LoadFired` → `pending_trio`, flushed 5 ms AFTER the response send (`pending_trio_due`, armed in the message arm after the response is out, `sleep_until(due)` — a real time gap, because `yield_now` is a task boundary, not a packet boundary, and `TCP_NODELAY`, already set since M91, cannot stop the client's loop from reading two arrived segments in one turn); `InfoChanged`/`ContextsRecreated` → `pending_prompt`, flushed by a `yield_now` branch with no delay, because Playwright waits for the context-destroyed/created pair before the next `evaluate` and a 5 ms delay there breaks the immediate next command (fix round 2 proved it: 227/230). The 5 ms `LoadFired` delay is a deliberate, measured deviation from Chrome's immediate delivery. `with_session_id` skips stamping when the text already carries a `sessionId`. One loader counter for the whole engine (`mint_loader_id` pub; the actor-local and server counters are gone — Defect C, a pre-existing bug). CDP only (BiDi has no AX events); no new methods; events only to `ax_enabled` sessions.

### §3.167 — M164: the BiDi `accessibility` locator reuses the AX tree's role/name computation

Chain item 8 of 25. `browsingContext.locateNodes` with an `accessibility` locator now matches elements by computed role + accessible name. The matching walks the DOM (start nodes, else the document root) depth-first pre-order: the node itself is checked when it is an Element, then the recursion descends into element children only — text nodes never match, and the DOCUMENT as a context node never matches (not an Element) while its element children are still searched. Match = (`role` absent OR `role == computed role`) AND (`name` absent OR `name == accessible name`), exact case-sensitive equality, no visibility filter (`display:none` elements still match — the spec has none). `name: ""` matches nameless elements (their accessible name IS `""`). A locator with NEITHER field is wire error `invalid selector` (new `BidiNodeError::InvalidSelector` → `error_code::INVALID_SELECTOR`, checked before any document use); a present-but-non-string `name`/`role` is `invalid argument` (parse tightening in `parse_bidi_locator`); unknown roles are an empty `nodes: []`, never an error. The role/name computation is the M153 tree builder's own: new `AxRoleName<'a>` (`crates/veyra-engine-api/src/ax.rs`) wraps a throwaway `AxBuilder`, builds the `id_index` once per call (aria-labelledby resolution) plus `title`/`focused` exactly as `build_ax_tree` does, and exposes `role_and_name(node)` — the ONLY place outside the tree builder that invokes `resolve_role`/`accessible_name`. The locator deliberately does NOT walk the built tree: the tree prunes `dropped` nodes and hides `display:none` ones, while the locator must match ALL elements (e.g. a plain `<div>` for `{role: "generic"}`). The existing `seen` dedup, `max_node_count` capping, and `bidi_node_remote_value` serialization run unchanged. Puppeteer's `aria/` selector drives this command over BiDi (verified in the installed 25.19.0). No CDP change, no new methods, no new events.

### §3.168 — M165: combined-mode pauses are arbitrated by a shared match-aware registry

Chain item 9 of 25. In `veyra both` a network or auth pause is now decided exactly once, by the side actually armed for it. The actor owns a `PauseMatcherRegistry` (`crates/veyra-devtools/src/actor.rs`): a map keyed by `(target_id, side, phase)` holding one `PauseMatcher` per armed session — CDP matchers keyed by the session's `context_id` (unique per session, so two default sessions never collide), BiDi matchers refreshed at the end of `rearm_session` and on `network_remove_intercept`, unregistered when a session's intercepts resolve. `would_emit_pause(query)` answers, for a given target/phase/URL, whether any matcher on the OTHER side would emit — it clones candidates out of the mutex before calling them, so no user code runs under the lock. The auto-continue rule (D2) is: continue only when the own side's match is empty AND the other side wouldn't emit either — five sites (CDP ResponsePaused, CDP AuthPaused, BiDi request/response/auth). Each pause carries a `PauseDecision` (an `mpsc::Sender<InterceptDecision>` plus an `AtomicBool` claim): the first `send` claims it, every later sender gets an honest "already resolved" error instead of a false `{}` success — and the engine is untouched, it keeps receiving on the same channel. Registration rides the existing CDP `interception_enabled` refcount (register at `Fetch.enable`, unregister at all six −1 sites; the plan listed six transitions and omitted the seventh, destroy-default-session at :6037 — the code has all seven) and the BiDi rearm/remove paths; the `Destroyed` arm is deliberately left mirroring the refcount (tab ids are never reused, so a stale matcher for a dead target is unreachable). What this does NOT do: no CDP response-stage support, no engine hook changes, no refcount changes, no new blocked event types. `fetch()` responses still never pause at the response phase (F1); the cache still ignores `no-store` (F2).


### §3.169 — M166: the Headers surface is a thin Boa wrapper over an ungated pure header-list core

`headers.rs` splits into a dependency-free core (normalize, sort, sort-and-combine, guards, `is_valid_token`) that runs in every build — including the stub battery, which is why stub went 66 → 75 — and a Boa surface (constructor, proto, install) that only marshals. The core/surface split is the same shape as the URLSearchParams native-iterator pattern the plan reused: the spec logic lives where tests can run it without a JS runtime, and the surface stays too thin to hide behavior. The forced `is_valid_token` move proves the rule: a shared helper must live in the ungated core, with js-gated callers (xhr/ws) importing it — never the reverse. Guards are checked in `check_mutation` before any write, with name/value validation first (so an invalid name on an immutable Headers throws the name error, not the guard error); the immutable message names the guard, which is what makes the negative control discriminating.


### §3.170 — M167: the spec's "body (null or a body)" and "disturbed" are two fields that compose

`ResponseData` carries `body: Option<Vec<u8>>` and `used: Cell<bool>` — the `Option` is the spec's "body (null or a body)", the `Cell` is the spec's "disturbed", and the two compose exactly the way Fetch §5.3 needs: a `None` body can never be unusable (consume succeeds with empty bytes WITHOUT disturbing, so `bodyUsed` stays false and the clone still works), while a `Some` body disturbs exactly once and every later consume rejects. There is no "locked" state because Veyra has no `ReadableStream`, so "unusable" collapses to `used` — the one place where the model is deliberately narrower than the spec, and the gate pins the boundary (opaque `text()` resolves `""` with `bodyUsed` still false). Clone independence falls out of construction, not of a special case: `build_response_object` always constructs `used: Cell::new(false)`, so a clone is a fresh body and cloning never disturbs the original — the only new check is the synchronous throw when the source is already used. A Boa detail worth keeping: `downcast_ref` yields a `GcRef` that cannot escape, so consume goes through `try_consume_this` (downcast + consume in one step) rather than a helper returning a reference. All wiring is in `bindings.rs` only (22 hits, one file) — the feature touches no other crate.

### §3.171 — M168: a forbidden header is a (name, value) pair, and the spec splitter keeps quotes

The forbidden predicate is over the pair, not the name: Fetch §2.2.2 step 3 is conditional on the value, and the value is parsed by "get, decode, and split", whose "decode" is isomorphic decoding, not unquoting. The algorithm collects a quoted string without extract-value, so the quotes are part of the returned item; empty items are appended, never skipped. That is why `"TRACE"` is sent and `TRACE` is dropped — the distinction is load-bearing, not pedantic, and the plan sketch that assumed unquoting was wrong (live `.bs` text, confirmed by the parent in eval §7.5). One predicate in `cors.rs` serves all three surfaces (XHR set-time, fetch strip, XHR send strip); the `Headers` guard (chain item 14) will call the same predicate instead of duplicating it. Part B needed no code: the `redirected` flag is a pure function of the redirect hop list (`!redirects.is_empty()`), and the fresh-hit path returns with hops still empty — the gate proves the plumbing rather than fixing it. The one case the gate cannot prove (redirect-then-304) is unreachable because revalidate headers are computed once for the original URL and cleared after the first send — a real limitation of the redirect loop, recorded as a follow-up.

### §3.172 — M169: upload events are a delivery-job sequence, and a captured prototype roots a dead realm

The upload surface is built on the M81 one-shot model: `send()` extracts the body and runs the blocking fetch hook inline, and ALL upload events fire later in the delivery job, before the response transitions. The flag `upload_has_listeners` (any `addEventListener` entry OR any set `on*` handler, evaluated at `send()` time) drives both the sequence and the CORS `force_preflight` flag — the live text's condition is ANY listener, and the flag is computed once at `send()`, so listeners registered after `send()` change nothing and pre-`open()` listeners still count (`open()` resets the flag, `send()` recomputes it). `upload_complete` is set at `send()` time to `body.is_none()`: a null body means no `loadstart` (the spec's upload-complete gate), while `processRequestEndOfBody` still fires `progress/load/loadend` with (0,0,false). The error arm mirrors the request error steps verbatim (`loadstart`, `error`, `loadend` — no `progress`), and the abort arm fires upload `abort` + `loadend` only while `!upload_complete`, between xhr `readystatechange` and xhr `abort`/`loadend`.

The milestone's lasting lesson is the m47 regression: a `make_native` closure captured a `JsObject` (the `ProgressEvent` prototype). Closures are stored opaquely — the collector cannot trace through them — so the captured `Gc` handle rooted a proto↔ctor cycle that survived `force_collect()` and kept the dead realm's document root alive across navigation, deterministically failing `old_root_released_after_navigation` in every js-on phase. The fix is structural, not local: prototypes are looked up from `__veyra_refs` at call time (`wrap_progress_event_with_values`), and the invariant is documented at the call site. Every future native constructor must follow the same rule — a captured `JsObject` in a `make_native` closure is a latent root-retention bug, not a shortcut. The abort path carries the one honest deviation: because `loadstart` fires in the delivery job rather than synchronously in `send()`, an abort between `send()` and the drain observes `[abort, loadend]` with no preceding `loadstart`.

### §3.173 — M170: constructed Request/Response share the fetch-response body model, and the guard arms finally call the one predicate

A constructed `Response` is the same `ResponseData` (body `Option<Vec<u8>>` + `used: Cell<bool>`, M167) that `fetch()` builds — the constructor only runs the initialize-a-response step over it, and `text()` / `json()` / `blob()` / `arrayBuffer()` are the same consuming Body-mixin methods, so `bodyUsed` semantics are identical for constructed and fetched responses. A constructed `Request` is a `RequestData` struct (method/url/headers/guard/mode/credentials/cache/redirect/integrity/keepalive/signal/duplex) whose `fetch(Request)` path reuses the existing fetch pipeline with init overrides applied on top — the Request is the input, not a second fetch implementation. The `redirect` field is a stored string the fetch loop never branches on (D1): a deliberate seam, not an oversight — honoring `error`/`manual` belongs to the fetch loop, not the constructor. The Headers guard wiring is the architectural close of M166 D3: the three guard arms (`Request`, `RequestNoCors`, `Response`) that returned `Allow` for everything now call the single value-aware `is_forbidden_request_header` predicate in `cors.rs` — the predicate lives in exactly one place, and `headers.rs` stays a pure name/value/immutable validator. The M169 constructor rule is now structural across both new constructors: `build_request_constructor` and `build_response_constructor` capture only `Rc<RefCell<HostState>>` in their `make_native` closures and look their prototypes up from `__veyra_refs` at call time, so no proto↔ctor cycle can be rooted through a closure. Install order in `install_globals` is `install_headers` → `install_response` → `install_request`, because both protos are built next to the response proto and stored in refs before either constructor reads them.

### §3.174 — M171: the sibling family is four live tree reads on the Node prototype, and the doctype's next element sibling really is `<html>`

The four getters add no state: each is a fresh walk over `children` (or the all-node sibling helpers) on every get, with `wrap_node` preserving identity — the same live-read discipline `firstElementChild` (M133) established, extended to the reverse direction and to the sibling chain. The interesting decision was placement, not the walk: the spec puts the sibling pair on `NonDocumentTypeChildNode` (Element + CharacterData only, with an explicit web-compat note excluding doctypes), but Veyra has no CharacterData proto or global at all, and a pinned regression check (`cdp-node-global.mjs:162`) fixes every text node's prototype to `Node.prototype`. A CharacterData proto would have to be invented together with the global and the re-pinning — a proto-chain milestone, not a four-getter one — so the pair landed on the shared Node proto and the over-exposure is documented as D1 with its values pinned. The doctype case is the proof the values are tree-faithful: `document.doctype.nextElementSibling` is `documentElement`, because `<html>` really does follow the doctype in the tree, and the builder's first test asserted `null` against that reality and lost. The fragment gap is the other lesson from this milestone: `document.createDocumentFragment` does not exist, which nobody knew until the plan asked to verify the trio on a fragment — a missing factory, not a missing getter.

### §3.175 — M172: the worker `navigator` is a plain object because there is no WorkerNavigator interface to instantiate, and the Headers proto must be rooted before `install_headers` runs

A dedicated worker's `navigator` is built by `build_worker_navigator` as a plain Boa object with eight getter-only accessors — there is no `WorkerNavigator` prototype object in the runtime (Boa 0.22.0 exposes no WebIDL interface machinery for it), so `instanceof` is false by construction, and the plain-object shape is the honest one: every member is a live getter over Rust state (`VEYRA_USER_AGENT`, the shared `navigator_platform()`, `available_parallelism`), never a stored snapshot. The same object is installed once per worker realm (`install_worker_globals`), so repeated reads return the identical object.

`Headers` in the worker scope exposed the per-scope proto rule: `install_headers` reads `__headers_proto` out of `__veyra_refs`, and the worker scope never builds that proto on its own — the first engine-test run failed with "Headers prototype not installed". The fix follows the M139 `XMLSerializer` pattern (build the proto, store it in refs, then install), and the same rule now covers every constructor whose proto is built lazily per scope: a worker install must root its proto in refs before the installer runs. The M166 follow-up that motivated this (`Headers` in workers) is closed; the remaining worker-surface gaps (fetch, XHR, WebSocket, storage, location, performance, `WorkerLocation`, nested workers) are a separate Tier 2, not this milestone.

### §3.176 — M173: scope resolution is a pure string lookup over a parse-time-sorted table, and the worker map gate lives at the one reader

The scopes implementation keeps the import map a plain-data structure: `ImportMap.scopes` is a `Vec` of `(scope-prefix URL, entries)` pairs sorted longest-prefix-first at parse time, and `lookup(specifier, referrer)` is a pure string operation — no Boa values, no GC roots, no closures. Scope keys are resolved to URLs once, at parse time, against the map's base; the runtime never re-resolves them. That is why the M169 rule (never capture a `JsObject` in a native closure) needed no new discipline here: the only closure touching the map is `import.meta.resolve`, and it captures `Option<String>` + `Option<ImportMap>` (plain data), recorded in the `loader.rs:476` comment.

The worker-map decision is architectural, not just a test: the document's loader and the worker's loader share one `SharedDocState`, and the document's map lives in that state because the document's loader needs it. The gate therefore cannot live in the shared state — it lives at the one reader, `VeyraModuleLoader::import_map()`, which returns `None` for workers before touching shared state. Every consumer of the map (`resolve_specifier`, `init_import_meta` for `import.meta.resolve`) reads through that method, so the empty worker map is enforced in exactly one place. The M172 leak happened because the old code read the shared state directly in the loader path; the fix is the reader gate, and the doc comment at `loader.rs:310–329` now records why the M136 §5.5 account was incomplete. The same "gate at the one reader" shape is the pattern to reuse whenever a per-realm value shares state with another realm.


### §3.177 — M174: replace and reload are drain-order decisions, not binding decisions

The M174 mechanism puts all three operations through the same queue the engine has used since M57: a binding never navigates or reloads inline, it appends an action and the drain acts after the script finishes. That is not just a convention — a reload rebuilds the runtime, so doing it mid-evaluation would re-enter the loader mid-script, and a navigation during a script would invalidate the very runtime the script runs in. `NavigateAction` carries the replace flag instead of becoming a second action type because the drain already branches on fragment-only vs full navigation; replace is a second dimension on the same branch (fragment-only replace swaps the entry in place, full replace calls `navigate_with_body_replace` with push disabled). `ReloadAction` is a separate type because it drains in its own slot: after navigations, before the `document.write` rewrite. The order is load-bearing — navigations change the document the reload would re-run, and the rewrite rebuilds the runtime, so anything queued for the old runtime must be applied first. A future operation that rebuilds the runtime belongs in its own drain slot in this same order, never inline in a binding and never before the navigations.

The fragment encoder is deliberately a pure function in `veyra-core` (`encode_fragment`, no Boa values, no GC roots): the hash setter parses its input in fragment state through it rather than reusing the full URL parser, which is why `"a b"` becomes `"a%20b"` and an already-encoded `"a%20b"` stays unchanged. The parent found the keep-set is narrower than the WHATWG fragment percent-encode set (it also encodes `#`, `\`, `^`, `{`, `|`, `}`, `[`, `]` — see eval §7 A1): the encoder was written as "keep URL-safe punctuation" rather than "encode only the fragment set". The fix is a widening of one keep-list, and the lesson is that a percent-encode set is defined by what the spec encodes, not by what looks safe to keep.

### §3.178 — M175: the exception object is built at the throw site from the realm global, and one dispatch core owns error reporting

The conversion did not thread a prototype through hundreds of helper
signatures: `construct_dom_exception` (`bindings.rs:833`) resolves
`DOMException.prototype` from the realm's global object at call time,
which is why the same code works in the window and worker scopes and
why no `make_native` closure captures a prototype (the M169 rule — a
captured proto roots a dead realm). The price is a fallback: if the
global lookup fails (a realm without the constructor installed, a
page-overwritten global), the throw degrades to the pre-M175 named
`Error` — name and message still travel, only `instanceof
DOMException` is lost, because a throw must never fail while building
its exception object. `named_error` is the single routing seam:
DOMException names build real instances, pure-JS names
(`TypeError`/`RangeError`/`SyntaxError`) keep the old shape, so
bindings that already called the helper converted for free and only
the local-helper files (IndexedDB, abort, selection) needed `ctx`
threaded through. Error reporting has the same shape: one core,
`dispatch_error_event` (`events.rs:663`), owns the re-entrancy guard
and the `ErrorReport` the 5-argument `onerror` call reads, and both
the uncaught-throw path and `reportError` enter through it — there is
no second dispatch site to keep in sync. The bare-message rule (N1)
lives at the two entry points, not in `script_errors`, which stays
formatted for automation; the worker path strips the formatted shape
by string surgery (`bare_worker_error_message`) because the thrown
value does not cross the worker boundary yet — threading it through
is the durable fix and a named follow-up.

### §3.179 — M176: one reporting helper owns every callback throw; the seam carries the thrown value

The callback seam changed shape: `call_stored_callback_thrown`
returns the host `JsError` AND the thrown Boa value
(`err.as_opaque()`), so `ErrorEvent.error` is the identical object
and the message is the bare message; `call_stored_callback` remains
as a discarding wrapper for the one caller whose exception
propagates (TreeWalker filter). All 20 record-and-continue call
sites funnel into `record_and_report_callback_error`, which is the
single place that decides record-vs-report: script error recorded
exactly once (automation `pageerror` unchanged), worker realms
record-only (the engine-api tick diff surfaces worker throws at the
worker global), every other realm reports through the M175
`dispatch_error_event` core with its re-entrancy guard. The
remaining direct `errors_staging.push` sites are host/native errors
and the executor eval paths, which already report — callback throws
have no other recording path left.

### §3.180 — Text encoding bindings (M177, 2026-12-08)

`crates/veyra-js/src/text_encoding_bindings.rs`: `TextEncoder` /
`TextDecoder` constructors installed by `install_globals` (window)
and `install_worker_globals` (worker). Pure core (`encode_usv`,
`encode_into_usv`, `DecoderCore` over `encoding_rs::Decoder`)
separated from the Boa bindings; 5 in-module unit tests.
`encoding_rs 0.8.44` is a `veyra-js` dependency behind the `js`
feature. Prototypes are looked up from `__veyra_refs` at call time
(M169 rule); getters brand-check via downcast; constructors
require `new`. BufferSource inputs reuse the existing
`array_buffer_bytes`/`typed_array_bytes` helpers (byteOffset /
byteLength respected). Document charset decoding
(`veyra-net/src/decode.rs`, M147) is untouched.

### §3.181 — WebSocket binary delivery (M178, 2026-12-09)

`veyra-net/src/ws_client.rs`: `WsInbound::Binary(Vec<u8>)` and
`WsOutbound::Binary(Vec<u8>)` carry the payload end to end (was a unit
variant, payload discarded). `veyra-js/src/ws_bindings.rs`: message
`data` is built as Blob (type "") or ArrayBuffer from `binaryType` at
delivery time; `send()` accepts Blob/ArrayBuffer/typed arrays/DataView
(byteOffset/byteLength respected) via the existing byte helpers;
invalid `binaryType` assignments are ignored (WebIDL enum).
`bufferedAmount` reads a shared `Arc<AtomicU64>` created in `spawn_ws`:
the binding adds queued bytes (text UTF-8 and binary alike), the socket
thread subtracts saturating after each write. No extensions, no worker
WebSocket.

### §3.182 — Nested browsing contexts (M179, 2026-12-09)

`crates/veyra-engine-api/src/frames.rs` (`sync_frames` in the
after-JS drain, recursive nesting, removal discards the context)
+ `crates/veyra-js/src/frame_bindings.rs` (IDL
src/srcdoc/name/contentWindow/contentDocument, identity-cached
WindowProxy, window parent/top/frames/length/frameElement).
BiDi `browsingContext.getTree` children + contextCreated/Destroyed
with evaluate/call/locate/disown/navigate routed by context id;
CDP `Page.getFrameTree` childFrames + frameAttached/Navigated/
Detached + per-frame executionContextCreated/Destroyed, evaluate/
callFunctionOn routed by contextId. Gate 16/16 both drivers,
regressions 252/252, matrix 201/92 (iframe VERIFIED→PARTIAL).

### §3.183 — Shadow DOM Tier 1 (M180, 2026-12-09)

`veyra-dom`: `NodeKind::DocumentFragment` + `ShadowRoot{mode,
host: Weak}`, slot assignment (first-of-name, flatten→fallback),
declarative `<template shadowrootmode>` post-parse transform.
`crates/veyra-js/src/shadow_bindings.rs`: attachShadow,
shadowRoot (open identity-stable, closed null), ShadowRoot proto
→ DocumentFragment → Node, HTMLSlotElement
assignedNodes/Elements, assignedSlot, createDocumentFragment.
Event retargeting + composedPath in bindings/events; CDP
`shadowRoots`/`shadowRootType`, BiDi NodeProperties `shadowRoot`
+ `mode`. Gate 15/15 both drivers, negctl 2/15 vs M179,
regressions 254/254, matrix 201/92.

### 3.184 bfcache Tier 1 (M181)

`crates/veyra-engine-api/src/bfcache.rs`: parking store in
Engine keyed (tab_id, history index), cap 2/tab LRU; TabJs +
Document park/restore, `Tab::restore_live` in veyra-core;
PageTransitionEvent + pagehide/pageshow dispatch in veyra-js.
Gate 13/13 both drivers, negctl 4/13 vs M180, regressions
256/256, matrix 201/92.

### §3.185 Frameset Tier 1 (M182)

Parser modes in veyra-html tree_builder; frames ride FrameRegistry;
layout allocates cols/rows cells in veyra-layout.

### §3.186 encode_fragment (M183)

veyra-core url::encode_fragment is a deny-set encoder matching the
WHATWG fragment percent-encode set; location.hash setter round-trips
`#` and braces verbatim.

### §3.187 frameLocator (M184)

Engine::layout_frames lays out child documents and merges geometry;
dispatch_mouse_event_in_frame descends translating coordinates;
actor routes key/insert by owning frame; CDP announces child
utility worlds and serves DOM.getFrameOwner.

### §3.188 Worker throw isolation (M185)

Tick dispatch drops the state borrow before worker inbound
handling; worker error recording is record-only per M176 intent.

### §3.189 cloneNode / append / prepend (M186)

Clone builds a fresh node tree from the source attributes and
(deep) children without copying listeners or shadow roots;
append/prepend share the insertion path with appendChild,
converting strings to text nodes and emitting mutation
records.

## §3.190 Event dispatch semantics (M187)
Dispatch records eventPhase per path step; stop-propagation
and stop-immediate are separate flags checked at object and
listener granularity in every dispatch loop (node, window,
merged main, Rust-side, non-node EventTargets). Passive
listeners cannot preventDefault. composedPath returns the
recorded path for node, window, and non-node targets.

## §3.191 Secure context + document timeline (M188)
isSecureContext derives live from the document/worker URL via
potentially-trustworthy rules. document.timeline is an
identity-stable DocumentTimeline whose currentTime shares the
performance.now origin.

## §3.192 Range mutation (M189)
Contained/partial node classification drives fragment
extraction/cloning/deletion with char-data slicing and text
splitting; Selection tracks backward direction for
setBaseAndExtent anchor/focus reporting.

## §3.193 CDP object realm discipline (M190)
Every CDP result path tags frame-realm objectIds f<frame>:<id>;
bare ids are main-realm only. DOM.resolveNode wraps nodes in
their owner realm (executionContextId threaded, owner wins on
disagreement); releaseObject/getProperties act only in the realm
the id names — no cross-realm fallback walks.

### 3.194 postMessage (M191)

Lihat ENGINE_DECISIONS §198 dan docs/POSTMESSAGE_EVALUATION.md.

### 3.195 Background page (M192)

Lihat ENGINE_DECISIONS §199 dan docs/PLAYWRIGHT_166_EVALUATION.md.

### 3.196 MessageChannel (M193)

Lihat ENGINE_DECISIONS §200 dan docs/STRUCTURED_CLONE_MESSAGECHANNEL_EVALUATION.md.

### 3.197 Batch kecil sisa (M194)

Lihat ENGINE_DECISIONS §201 dan docs/SMALL_BATCH_RERUN8_EVALUATION.md.

### 3.198 Upload file automation (M195)

Lihat ENGINE_DECISIONS §202 dan docs/FILE_UPLOAD_EVALUATION.md.

### 3.199 Clone spek penuh (M196)

Lihat ENGINE_DECISIONS §203 dan docs/CLONE_EVALUATION.md.

### 3.200 Batch kecil sisa clone (M197)

Lihat ENGINE_DECISIONS §204 dan docs/CLONE_BATCH_EVALUATION.md.

### 3.201 ResizeObserver + blob URL (M198)

Lihat ENGINE_DECISIONS §205 dan docs/RESIZE_BLOB_EVALUATION.md.

### 3.202 Re-run tiga testing 10 (M199)

Lihat ENGINE_DECISIONS §206 dan docs/RERUN10_EVALUATION.md.

### 3.203 Audit & gap closure putaran 1 (M200)

Lihat ENGINE_DECISIONS §207 dan docs/AUDIT_M200.md.

### 3.204 ANTRE-1 High keamanan (M201)

Policy layer: sandbox token/interseksi, CSP dasar,
mixed-content/PNA block, SameSite, integrity,
automation endpoint loopback check.

### 3.205 Sisa ANTRE-1 (M202)

Policy eval gate, address-space pinning, automation
token auth.

### 3.206 ANTRE-2 batch A (M203)

Resource caps engine-wide; traverse tak coalesce.
### 3.207 M204 ANTRE-2 batch B

Kejujuran automation CDP/BiDi; regresi 361/361.

### 3.208 M205 ANTRE-2 batch C

CSS/layout/parser; regresi 363/363 builder.

### 3.209 M206 ANTRE-3 Batch A

Perf/cap; regresi 364/365 parent.

### 3.210 M207 ANTRE-3 Batch B

Correctness; regresi 367/367.

### 3.211 M208 ANTRE-3 Batch D

Loader async; regresi 369/369 efektif; gate READY.

### 3.212 M209 ANTRE-3 Batch C

Rendering; ANTRE-3 tuntas; gate READY.

### 3.213 M210 IO Tier 2

IO Tier 2 + scroll events; regresi 373/373 efektif.

### 3.214 M211 dynamic loading
Dynamic img/script/link memuat resource semua skema; CSP/SRI/interception/network-log.

### 3.215 M212 Puppeteer 26.3
Client BiDi puppeteer-core 26.3.0.

### 3.216 M213 resource resolution
base href + srcset + @import di semua konsumen loader/paint/JS.
### 3.217 M214 popup+fileChooser
Semua frame; opener; SerializedValue bertipe.
### 3.218 M215 picture/DPR
img_element_source_url; DPR per-tab.
### 3.219 M216 observer/scroll
IO root/clipping/takeRecords; scrollend 120ms.

### 3.220 M217 WindowProxy
WindowRegistry pure-data lintas-tab.

### 3.221 M218 offline
Flag offline per-tab.

### 3.222 M219 import-layer
Layer registry.

### 3.223 M220 medium cleanup
Network correctness batch; lihat M220_EVALUATION §7.
