# M88 Evaluation — Scrolling (Tier 1)

## §1. Design decisions (from the plan §0, as built)

### §1.1 Two scroll mechanisms, not one — option (b)
Container scroll reuses the existing machinery: `compute_overflow`
gives every node `overflow_size` + `clip`; `collect_scroll_containers`
makes a scroll layer iff clip is set AND overflow exceeds content by
> 0.01; `ScrollState` clamps `[0, max]`; `set_scroll` sets the offset
+ damages the clip rect (re-composite, never re-rasterize).

Document scroll does NOT make the root a scroll layer (option (a),
rejected: the root raster would become full-document-sized —
Wikipedia ~800×15000+ px ≈ 48 MB+ pixmap, slower first paint, an RSS
regression against the M70/M74 ~75 MB story). Option (b), as built:
the document offset lives in the Compositor (`doc_offset` +
`doc_max` fields, `LayoutPoint`); the root raster stays
viewport-sized but is **re-rendered windowed** on document scroll
(the root layer's own items are translated by −doc offset at
rasterize time; the root layer is marked raster-dirty + full-viewport
damage + frame requested), and the backend applies `T(-doc_offset)`
to the root layer's CHILDREN at blit time (their rasters are
page-coordinate; the root's own raster is pre-shifted so it gets no
extra transform). Seam: a `doc_offset: LayoutPoint` field on `Layer`
(default (0,0), set only on the root by
`Compositor::set_document_scroll`); `blit_layer` recurses into
children with `eff_transform * T(-layer.doc_offset)` (identity for
non-root layers); `rasterize_layer` takes the doc offset for
top-level layers' own items only, passes (0,0) to children.
Per-scroll cost was planned as one viewport re-raster — see §5.1
for the correction (a document scroll now also rebuilds layers).

### §1.2 A `ScrollHook`, following the existing hook pattern
`ScrollHook = Rc<dyn Fn(&NodeRef, f32, f32) -> bool>` in
`runtime.rs` (after `HitTestHook`), installed per-runtime by the
Engine in `setup_js_for`; `HostState.scroll_hook: Option<ScrollHook>`
+ `scroll_maps: ScrollMaps`. State lives in `HostState.scroll_maps`
(plain f32 data, no JS values, no OnceLock): `info: HashMap<usize,
ScrollInfo>` (offset, max, overflow size, clip rect in page coords),
`adjust`, `doc_offset: Cell<(f32,f32)>`, `doc_max: Cell<(f32,f32)>`,
`dirty: Vec<NodeRef>`, `doc_dirty: Cell<bool>`. Single writers
`apply_scroll` / `apply_document_scroll` (clamp, store, update
`adjust`, record dirty) are used by BOTH the `ScrollHook` closure
and the Engine — one clamp, one walk. Bindings update HostState
synchronously (reads correct in-script); the Engine syncs to the
compositor in `after_js_for` via `ScrollMaps::take_updates()`
(active tab only; background tabs sync on the ensure_compositor
re-apply, mirroring the canvas `canvas_tab` pattern — **no separate
`paint()` tab-change scroll sync**: a tab switch always rebuilds the
layers, so the ensure_compositor re-apply is the one mechanism; a
paint-time sync would always no-op or be redundant). The hook is
the only WRITE path to `scroll_node`. Non-finite (NaN/±Inf) scroll
values are sanitized to 0 inside `apply_scroll` /
`apply_document_scroll`.

**Deviation from the plan (§0.2):** reads (`scrollTop` getter,
`scrollHeight`) go through HostState directly, not a hook — the
hook is the write path only. `window.scrollX/scrollY/pageXOffset/
pageYOffset` do NOT require the hook (stored document offset,
`innerWidth` precedent — the bare runtime reads 0 honestly);
`document.scrollingElement` is pure DOM, no hook. All other scroll
members throw `TypeError` without the hook (the
`getBoundingClientRect` precedent).

### §1.3 Rects move — the adjust-map seam
Per-tab `scroll_adjust: HashMap<usize, (f32, f32)>` (node ptr →
cumulative ancestor CONTAINER scroll offsets) consulted by the
layout hook (rect − adjust − doc_offset), the hit-test hook, and
`dom_geometry`. The document offset is NOT folded into the map
(document scroll is then O(1), not O(nodes)). Maintained
incrementally by the scroll writer (walk the scrolled container's
DOM subtree via `traversal::descendants`, add the delta to each
descendant's entry — only entries that exist are touched; the
container's own rect does NOT shift) and recomputed from scratch
at layout refresh (DOM walk: adjust(child) = adjust(parent) +
parent's own offset).

### §1.4 Wheel input is real on both drivers
CDP `Input.dispatchMouseEvent` `mouseWheel` (was "unsupported
operation") now calls `EngineActor::wheel_scroll` (new
`EngineCommand::WheelScroll`, no interception hooks — a wheel
dispatches no JS event and cannot navigate). BiDi
`input.performActions` wheel (was validated-then-refused "wheel
input is not supported") now builds a `SourcePlan` (kind Wheel,
`pointer_type` Mouse as neutral default — nothing in the wheel
path reads it); `pause` → `TickAction::Pause`; `scroll` validates
integer x/y/deltaX/deltaY + optional duration + origin
viewport/pointer string; element-object origin sets
`saw_element_origin` → the whole call is refused AFTER validation
with the pointerMove message pattern. The `saw_wheel` flag and its
refusal block are removed. `EngineCall::Wheel` + `exec_call` arm →
`actor.wheel_scroll`; `compute_call` Wheel arm (Viewport → (x,y);
Pointer → first positioned pointer by source id for determinism +
(x,y); the preflight guarantees a position exists); `perform_actions`
preflight extended (pointer-origin wheel errors when NO pointer
source is positioned, same shape as the pointerMove preflight,
before ANY dispatch); the dispatch loop sleeps for Wheel
`duration_ms` like PointerMove (M67 deviation (e)).

`Engine::wheel_scroll(x, y, dx, dy)`: hit-tests the point, walks UP
via `veyra_dom::parent_node` from each hit to the first scrollable
ancestor — the hit list alone is not enough, a child can overflow
its container's border box — else the document; returns true when
an offset actually moved. Always succeeds (Chrome does not error
when nothing scrolls).

### §1.5 `scroll` events are NOT in Tier 1
The engine dispatches no JS events on its own (M80 finding).
`behavior` is accepted and IGNORED (instant only).

### §1.6 Tier 1 floor (shipped)
JS `window.scrollTo/scrollBy/scroll`, `Element.scrollTo/scrollBy/
scroll`, `Element.scrollIntoView` (block/inline
`start|center|end|nearest`; `behavior` accepted, ignored),
`scrollTop/scrollLeft` (get/set, clamped), `scrollHeight/
scrollWidth` (read, = overflow size), `document.scrollingElement`
(returns `documentElement`); a `ScrollHook` in `runtime.rs`;
document-scroll mechanism (§1.1); rect movement (§1.3); CDP
`DOM.scrollIntoViewIfNeeded` REAL (was an M27 no-op, exact error
strings kept); `Page.getLayoutMetrics` `visualViewport.offsetX/
offsetY` + `layoutViewport.pageX/pageY` reflect document scroll;
CDP `Input.dispatchMouseEvent` `mouseWheel` real; BiDi
`input.performActions` wheel real for viewport/pointer origins
(element origin stays refused like `pointerMove`).

`scrollIntoView` math is ONE pure shared function:
`scroll_into_view_offsets(target_rect, ancestors, block, inline)`
in `veyra-js/src/scroll.rs`, plus `scroll_into_view_ancestors(maps,
root, node, viewport)` (DOM parent walk, nearest first; scrollable
ancestors get clip in viewport coords = page clip − adjust − doc
offset; the document is the last entry with clip = the viewport
rect). Used by the JS binding (options parsed: boolean legacy
true→start/false→end, object `{block, inline}`, defaults
start/nearest, `behavior` ignored) and by CDP `dom_scroll_into_view`
(always nearest/nearest). The function simulates the target rect
shifting by −delta per ancestor scrolled; an ancestor's own rect
never moves when a descendant scrolls.

**Scroll offsets survive layout rebuilds** (a deviation from the
current compositor behaviour, recorded): `refresh_scroll_info`
PRESERVES offsets across refresh (clamped to the new max);
`ensure_compositor` re-applies preserved offsets after `set_content`
(new `Compositor::set_scroll_by_ptr`); `Compositor::set_scroll` /
`set_document_scroll` skip damage + frame request when the offset
is unchanged (return contract unchanged — still returns true when
the layer exists). `mark_style_dirty` / `mark_layout_dirty` /
`mark_paint_dirty` all set `compositor_dirty`, so without the
re-apply every rebuild would reset scrolls.

The CLI `scroll` command routes through the same Engine
`apply_scroll` (updates HostState when a runtime exists, compositor
always). Edge: with no runtime (no JS ever ran), a CLI scroll moves
pixels but `dom_geometry` cannot know — documented edge, debug tool
only.

Drive-bys: the stale "no scrolling exists" comment on
`history_scroll_restoration_manual` (`runtime.rs`) and on
`scrollRestoration` (`bindings.rs:4655`) are fixed ("scrolling
exists now, but restoration across navigations is still
unimplemented"); the stale sentence in `dom.rs`'s module doc is
fixed; `LayoutMetrics` gains a `scroll: LayoutPoint` field and its
stale "No scrolling or pinch zoom exists" comment is fixed.

## §2. What was built

New files:

- `crates/veyra-js/src/scroll.rs` (628 lines): `ScrollInfo`,
  `ScrollMaps` (+ `take_updates` → `ScrollUpdates`),
  `is_document_element`, `apply_scroll`,
  `apply_document_scroll`, `Align` + `parse_align`,
  `SivAncestor`, `scroll_into_view_offsets`,
  `scroll_into_view_ancestors`. 7 pure `#[test]`s.
- `crates/veyra-js/src/scroll_bindings.rs` (389 lines):
  `install_scroll` — Element `scrollTo`/`scroll`/`scrollBy`/
  `scrollIntoView` + `scrollTop`/`scrollLeft` (get/set) +
  `scrollHeight`/`scrollWidth` (read) on `__element_proto`;
  `document.scrollingElement` on `__document_proto`;
  `window.scrollTo`/`scroll`/`scrollBy` + `scrollX`/`scrollY`/
  `pageXOffset`/`pageYOffset` on the global. Helpers:
  `require_scroll_hook`, `current_offset`, `scroll_info`,
  `document_element`, `opt_number`/`opt_string`,
  `parse_scroll_xy` (options object defaults to the current
  offset; two-number form defaults to 0),
  `parse_scroll_into_view_options`.
- `crates/veyra-js/tests/scroll.rs` (137 lines): 4 Boa tests.
- `crates/veyra-devtools/tests/client/cdp-scroll.mjs` (345 lines):
  Gate 1, 28 assertions, groups 1–7.
- `crates/veyra-bidi/tests/client/puppeteer-scroll-bidi.mjs`
  (230 lines): Gate 1 over BiDi, 22 assertions, groups 1–6.

Changed files (engine + drivers + tests):

- `crates/veyra-js/src/runtime.rs`: `ScrollHook` type (after
  `HitTestHook`), `HostState.scroll_hook` + `scroll_maps`
  fields + `Default` init, `BoaRuntime::set_scroll_hook`,
  `BoaRuntime::scroll_maps()`.
- `crates/veyra-js/src/lib.rs`: `pub mod scroll;` +
  `mod scroll_bindings;`, re-exports.
- `crates/veyra-js/src/bindings.rs`: `install_scroll` called
  after `css` (M87), before `xhr`; install-order comment
  updated (scroll added).
- `crates/veyra-engine-api/src/dom.rs`: `refresh_scroll_info`
  + `collect_scroll_info` + `collect_adjust` (new, after
  `refresh_geometry_map`); `hit_test` signature now `(map,
  adjust, doc, root, x, y)` with per-rect translation;
  `dom_geometry` translates `own.content` + `frags` by
  −(adjust + doc); `dom_scroll_into_view` is REAL
  (nearest/nearest via shared math, exact error strings kept,
  no-runtime → Ok).
- `crates/veyra-engine-api/src/lib.rs`: `ScrollHook` import;
  `LayoutMetrics.scroll` field; `layout_metrics()` fills
  `scroll` from the active tab's runtime doc offset;
  `setup_js_for` installs the `ScrollHook` (closure captures
  `maps.clone()` + document root), layout hook subtracts
  adjust + doc_offset, hit-test hook passes adjust + doc to
  `hit_test`; `layout()` calls `refresh_scroll_info` next to
  `refresh_geometry_map`; `after_js_for` drains scroll updates
  (active tab only); `ensure_compositor` clones scroll maps
  before the field destructure and re-applies preserved
  offsets after `set_content`; `elements_from_point` passes
  adjust + doc; `scroll_node` routes through new
  `apply_scroll`; new `apply_document_scroll(x, y)` and
  `wheel_scroll(x, y, dx, dy) -> bool`.
- `crates/veyra-compositor/src/layer.rs`: `Layer.doc_offset:
  LayoutPoint` field (default (0,0), set only on root);
  `find_scroll_by_ptr(ptr)`; `build_layers(list, tree,
  doc_offset)` — non-scroll child layers clamp to the visible
  window `(doc_offset, viewport size)`; the ROOT keeps the
  unshifted viewport clamp (shifting the root's clamp would
  double-shift its raster — its rasterize translation already
  adds `doc_offset` to `bounds.origin`); all 8 test call sites
  updated with `LayoutPoint::new(0.0, 0.0)`.
- `crates/veyra-compositor/src/compositor.rs`: `Compositor`
  fields `doc_offset` + `doc_max` (`LayoutPoint`);
  `set_content` computes `doc_max` from tree root
  `overflow_size` − viewport (floored 0), clamps preserved
  `doc_offset`, re-applies it to the fresh root layer, passes
  `self.doc_offset` to `build_layers`; `set_scroll_by_ptr(ptr,
  x, y)`; `set_document_scroll(x, y) -> bool` (clamp to
  doc_max, set root layer's `doc_offset`, mark ONLY the root's
  own raster dirty — NOT `mark_subtree_dirty` — damage full
  viewport, request frame; returns true when the offset moved,
  false when unchanged); `rasterize_dirty` passes
  `self.doc_offset` to top-level `rasterize_layer` calls;
  `rasterize_layer(layer, rasterizer, doc_offset)` translates
  top-level own items by −(bounds.origin + doc_offset), (0,0)
  to children.
- `crates/veyra-compositor/src/backend.rs`: `blit_layer`
  recurses into children with `eff_transform *
  T(-layer.doc_offset)` (identity for non-root layers; doc
  offset propagates through `eff_transform` so nested layers
  get the doc shift); `SoftwareBackend::composite` now fills
  the fresh target with `Color::WHITE` before blitting (canvas
  default is opaque white — see §5.2); the
  `software_backend_applies_clip_and_transform` test now
  expects opaque white outside the clip/transform (was
  transparent).
- `crates/veyra-devtools/src/actor.rs`: new
  `EngineCommand::WheelScroll { target_id, x, y, delta_x,
  delta_y, reply}` + `EngineActor::wheel_scroll` method;
  handler arm switches to the tab, calls
  `engine.wheel_scroll(...)`, replies `()`.
- `crates/veyra-devtools/src/server.rs`:
  `Page.getLayoutMetrics` uses `metrics.scroll` for
  `layoutViewport.pageX/pageY`, `visualViewport.offsetX/
  offsetY` + `pageX/pageY`, `cssLayoutViewport.pageX/pageY`,
  `cssVisualViewport.offsetX/offsetY` + `pageX/pageY` (was
  all hardcoded 0); `Input.dispatchMouseEvent` `mouseWheel`
  is now a real path (x/y/deltaX/deltaY parsed as numbers
  defaulting 0, calls `actor.wheel_scroll`; the "unsupported
  operation" early return removed).
- `crates/veyra-bidi/src/input.rs`: `SourceKind::Wheel` +
  `TickAction::Wheel { x, y, delta_x, delta_y, duration_ms,
  origin}`; wheel arm in `extract_actions` builds a
  `SourcePlan`; `EngineCall::Wheel { x, y, delta_x, delta_y}`
  + `exec_call` arm → `actor.wheel_scroll`; `compute_call`
  Wheel arm; `perform_actions` preflight extended; test
  renamed to
  `extract_wheel_is_supported_and_element_origin_is_not`.
- `crates/veyra-devtools/tests/integration.rs`: fixture
  `dom_fixture_html()` gains a scrollable container appended
  inside `#app` (after the `<p>`): `<div id="scroller"
  style="width:200px;height:200px;overflow:auto"><div
  style="height:550px"></div><div id="deep"
  style="height:50px">Deep</div></div>` — #deep AFTER a 550px
  spacer (content y 550..600, clip 200 → nearest scrolls to
  400). Both `scrollIntoViewIfNeeded` tests updated to assert
  the scroll actually happens (`scrollTop == 400.0`); the
  stale `input_dispatch_mouse_event_wheel_is_error` test is
  now `input_dispatch_mouse_event_wheel_succeeds` (wheel
  succeeds and the document scrolls by exactly the delta —
  see §5.5).
- `crates/veyra-engine-api/tests/composite.rs`: new
  `engine_document_scroll_windowed_reraster` with `DOC_HTML`
  (red 800×300 + blue 800×300 + opacity-0.5 green 50×50 +
  green 800×300 = 950px tall in 800×600 viewport, doc_max
  (0,350)): first frame pixel (50,250) red + (25,525) blue;
  scroll 100 → rasterized_layers == 2, pixel (50,250) blue,
  (25,525) blended green (g dominant, a 255); clamp 9999 →
  root `doc_offset` == (0,350), pixel (50,550) green
  (0,128,0); unchanged scroll 350 → rasterized_layers == 0.
- Stale wheel-absence assertions updated in FOUR places (the M81
  lesson — grep both places; the fourth was found by the battery,
  see §5.5): `crates/veyra-devtools/tests/client/
  cdp-input-mouse.mjs` group 4 (wheel now succeeds, `scrollY`
  stays 0 on the short fixture), `crates/veyra-bidi/tests/client/
  puppeteer-input-bidi.mjs` step 15 (wheel now succeeds, `scrollY`
  0; header note about "no scrolling" corrected),
  `crates/veyra-bidi/tests/client/raw-input-bidi.mjs` phase C
  (well-formed wheel now `expectSuccess`, `scrollY` 0; malformed
  wheel still `invalid argument`; element origin still
  `unsupported operation`), and `crates/veyra-devtools/tests/
  integration.rs` `input_dispatch_mouse_event_wheel_is_error` →
  `input_dispatch_mouse_event_wheel_succeeds` (wheel succeeds and
  the document scrolls by exactly the delta on the ~700px
  fixture).

## §3. Gates

Gate 1 (both drivers, local fixtures only, debug binary):

- CDP `crates/veyra-devtools/tests/client/cdp-scroll.mjs` —
  **28 assertions, ALL OK, exit 0.** Groups 1–7 per plan §2.
  Groups 6 and 7 reset the document scroll to 0 first (the wheel
  hit-tests in viewport coordinates). Group 5 asserts
  `Page.getLayoutMetrics` `visualViewport.offsetY === 600`.
  Group 7 asserts `DOM.scrollIntoViewIfNeeded` on #deep succeeds
  AND `scrollTop === 400`, and on a detached node errors with
  the exact string "Node is detached from document" (via the
  `objectId` path).
- BiDi `crates/veyra-bidi/tests/client/puppeteer-scroll-bidi.mjs`
  — **22 assertions, ALL OK, exit 0.** Groups 1–6 (no group 7,
  no getLayoutMetrics — BiDi has neither; group 5 asserts
  `scrollY` via evaluate). Group 6 uses
  `page.mouse.wheel({ deltaY: 120 })`, which Puppeteer sends as
  a `performActions` wheel.

Shared fixture (both gates, byte-identical HTML): `#vbox`
200×200 `overflow:auto` (spacer 550 + `#deep` 50 + tail 400 =
content 1000, max scroll 800), `#hbox` 200×100 `overflow:auto`
(inner 600×20), 2000px tail (document ~2300 tall).

## §4. Unit + integration tests

- `cargo test -p veyra-js --lib scroll::` — **7/7** (clamping +
  adjust update, non-scrollable/unknown refusal, document clamp
  + dirty flag + drain, document-element routing, siv
  start/end/center/nearest, nested ancestors, parse_align
  defaults).
- `cargo test -p veyra-js --test scroll` — **4/4** Boa tests
  (surface present, members throw `TypeError` without a hook,
  `scrollX/scrollY/pageXOffset/pageYOffset` read 0 without a
  hook, `scrollRestoration` stored attribute still works).
- `cargo test -p veyra-compositor` — **24/24** (incl. the
  updated `software_backend_applies_clip_and_transform`).
- `cargo test -p veyra-engine-api --lib` — **7/7**.
- `cargo test -p veyra-engine-api --test composite` — **6/6**
  (incl. new `engine_document_scroll_windowed_reraster`).
- `cargo test -p veyra-devtools --test integration dom_scroll`
  — **2/2** (both `scrollIntoViewIfNeeded` tests, asserting the
  scroll actually happens).
- `cargo test -p veyra-bidi` input tests — **7/7** (incl.
  renamed `extract_wheel_is_supported_and_element_origin_is_not`).
- The three updated stale-assertion gate scripts re-run green
  standalone: `cdp-input-mouse.mjs`, `puppeteer-input-bidi.mjs`,
  `raw-input-bidi.mjs` — exit 0 each.

## §5. Deviations, corrections, and bugs found by testing

### §5.1 Child-layer bounds clamp gap (REAL, fixed)
`finish_bounds` clamps non-scroll layers to the viewport, so an
opacity/transform/clip layer below the fold gets an empty/sliver
raster and can never scroll into view. First symptom: the engine
test's opacity child showed alpha 0 after a document scroll.
**Fix (option 6):** `build_layers` clamps non-scroll CHILD layers
to the shifted window `(doc_offset, viewport)` (the root keeps
the unshifted clamp); `set_document_scroll` returns bool
"changed"; the Engine marks `compositor_dirty = true` after a
document scroll that moved (3 sites: `after_js_for` drain,
`apply_scroll` document branch, `apply_document_scroll` both
branches) so the next composite rebuilds layers with the new
window. **Deviation from the plan's "one viewport re-raster per
document scroll":** a document scroll now rebuilds layers +
re-rasterizes the visible layers (root windowed + visible
children); container scrolls are unaffected (still free, no
re-raster). Scroll containers are unaffected by the clamp (never
clamped); the doc-offset blit propagation through
`eff_transform` is correct for arbitrary nesting.

### §5.2 Canvas background transparency gap (REAL, fixed by drive-by)
The display list's viewport-sized background rect is a PAGE item
at the origin, so after a document scroll it no longer covers the
bottom of the windowed root raster — scrolled frames showed
transparent pixels where the page background belongs (opacity
child blended over transparent → alpha 128 instead of 255).
**Fix:** `SoftwareBackend::composite` fills the fresh target with
opaque white (`Color::WHITE`) before blitting (canvas default).
A coloured canvas background (scrolls vs fixed) is a paint
question, not a scroll one. The one test that encoded the old
transparent contract (`software_backend_applies_clip_and_transform`)
now expects opaque white outside the clip/transform.

### §5.3 Wheel RefCell panic (REAL, fixed — found by Gate 1)
First Gate 1 run: 23/26, then `mouseWheel` → "DevTools server
is shutting down". Root cause: the engine actor thread PANICKED
— `RefCell already borrowed` at `scroll.rs:215`
(`maps.info.borrow_mut()` inside `apply_scroll`) because
`Engine::wheel_scroll` held `maps.info.borrow()` (via the
`entry` reference) across the `self.apply_scroll(...)` call.
**Fix:** `wheel_scroll` copies the offset out (`.filter(|e|
e.scrollable()).map(|e| (e.offset_x, e.offset_y))`) and drops
the borrow before scrolling. Audited the other `info.borrow()`
sites: `ensure_compositor`'s re-apply loop calls compositor-only
methods (no map mutation); `current_offset`/`scroll_info`
copy values out; `refresh_scroll_info` borrows sequentially in
scoped blocks; `scroll_into_view_ancestors` only reads. No
other re-entrant borrow.

### §5.4 Gate fixture corrections (gate bugs, engine correct)
- **Centering was unreachable:** #deep's centre (content y 575)
  can never reach the clip centre (100) with max scroll 400 —
  `center` (475) and `start` (550) both correctly clamped to
  400, and the gate wrongly expected 475. Fixed by adding a
  400px tail below #deep (content 1000, max scroll 800);
  `scrollHeight` 1000, clamp 800.
- **No-arg `scrollIntoView()` is `start`, not nearest:** the
  spec default is `block: "start"`, `inline: "nearest"` — the
  gate wrongly expected 400 (nearest); the engine's 550 is
  correct. Expectation fixed to 550 in both gates.
- **CDP gate is raw WebSocket, not Playwright:** the first
  version used `page.context().newCDPSession(page)`, which needs
  `Target.attachToBrowserTarget` — Veyra does not implement it
  (pre-existing gap, §6). Rewrote `cdp-scroll.mjs` on the proven
  `cdp-input-mouse.mjs` raw-WS pattern (fetch `/json/list` →
  page WS → `send`/`evalValue` helpers, poll-for-load after
  `Page.navigate`).

### §5.5 The stale wheel test, twice (test bugs, engine correct)
The battery's default phase failed the pre-existing
`input_dispatch_mouse_event_wheel_is_error` (compiled before
the fix); realtext failed the first renamed version
`wheel_succeeds`, which asserted `scrollY === 0` — wrong: the
`dom_page()` fixture is ~700px tall in a 600px viewport, so the
document IS scrollable and the wheel at (135, 85) over #target
walks up to the document and scrolls it by exactly the delta
(`scrollY === 120`). Final assertion: wheel succeeds AND
`scrollY === 120`. The fixed test passes in the nodefault phase
(0 failures there).

### §5.6 Plan deviations (recorded in §1)
Reads via HostState, not a hook (§1.2); `scrollX/scrollY` need
no hook (§1.2); scroll offsets survive layout rebuilds (§1.6);
document scroll rebuilds layers + re-rasterizes (§5.1); white
canvas fill drive-by (§5.2); no separate `paint()` tab-change
scroll sync (§1.2).

### §5.7 Stale "no scrolling" comments (drive-by, found by the
M81-lesson grep after the suites)
Five comments/messages still said Veyra has no scrolling; all
fixed (comment-only, except the one error string, which no test
asserts — verified by grep + `cargo test -p veyra-js --lib
intersection` 5/5): `dispatch.rs` captureScreenshot
`origin: "document"` ("no full-document capture" now);
`server.rs` getLayoutMetrics ("no pinch zoom; offsets come from
`metrics.scroll`"); `server.rs` `DOM.scrollIntoViewIfNeeded`
("Real since M88"); `server.rs` `DOM.getContentQuads` ("Quads
relative to the viewport (scroll-adjusted)"); `form.rs` fragment
navigation ("fragment scrolling is not implemented");
`intersection.rs` root comments + error message ("non-null roots
are not supported"). Left alone: `layer.rs:421` ("Content smaller
than the viewport: no scrolling" — still true for that case) and
`server.rs:2590` (captureScreenshot clip — still errors
beyond-viewport).

## §6. Verification (builder runs, `~/workspace/m88-logs/`,
UTC; M87 parent baselines in brackets)

Builds: `cargo build --offline` debug + release, exit 0 both
(debug 51.70 s, release 2 m 16 s; rebuilt after the §5.3 fix:
debug 16.81 s, release 1 m 11 s).

Battery (`run-battery.sh`, 07:46–08:17 UTC, ~30 min):

- default **1391 passed / 1 failed** [M87: 1380/0] — the 1 is
  `input_dispatch_mouse_event_wheel_is_error`, compiled before
  the §5.5 fix; the fixed test passes in nodefault.
- real-text **1411 passed / 1 failed** [M87: 1400/0] — the 1 is
  the intermediate `wheel_succeeds` with the wrong `scrollY ===
  0` expectation (§5.5); fixed afterwards.
- no-default **1392 passed / 0 failed** [M87: 1380/0].
- stub **52 passed / 0 failed** [M87: 45/0] (+7 pure scroll
  lib tests).
- true-no-default **71 passed / 47 failed** [M87: 70/47] — the
  47-failure set is BYTE-IDENTICAL to M87's (diff empty); the
  +1 pass is the new `engine_document_scroll_windowed_reraster`.
- fuzz **2000/2000, 0 panics, slowest 13,775 µs** [M87:
  2000/2000, slowest 10,128 µs].
- M11 style + geometry hashes unchanged ✓✓.
- Cross-check: 1391+1411+1392+52+71 = **4317 passed**;
  1+1+0+0+47 = **49 failed**. M87 sum 4275/47. Delta +42 =
  44 new-test passes (7 scroll lib × 4 phases + 4 Boa scroll ×
  3 phases + 1 composite × 4 phases) − 2 wheel-test passes lost
  to the two pre-fix states in default/realtext. The math closes
  exactly; a parent re-run on the final tree should read
  default 1392/0, realtext 1412/0.

Regressions (`run-regressions.sh`, ~10 min): **91/91, fail=0**
[M87: 89/89] — the two new gate scripts joined the glob
automatically, as expected.

Raw (`run-raw.sh`): **9/9, fail=0** [M87: 9/9].

Gate 3 (`run-gate3.sh`): **23/23, fail=0** [M87: 23/23].

Probes (inside the regression run): **11/11 both drivers**,
`firstFailure: null` on every site. The M71 checklist lines
flipped: `"typeof window.scrollTo":"function"` and `"typeof
Element.prototype.scrollIntoView":"function"` on both drivers
(were `"undefined"`). The remaining `"undefined"` /
`"threw: … is not defined"` lines are unchanged from M87
(`ResizeObserver`, `matchMedia`, `navigator.serviceWorker`,
`attachShadow`, `div.animate`).

Open items (not in M88 scope):

- **Nested scroll containers, blit gap (pre-existing, unprobed):**
  a scroll layer's own offset is applied to its own raster
  only, NOT propagated to children — nested scroll containers
  are visually unshifted by an ancestor's scroll. (The document
  offset IS propagated through `eff_transform`, so this gap is
  container-only.) No gate covers it; a probe would settle it.
- `scroll` events (engine dispatches no JS events on its own —
  M80 finding, still true).
- Smooth scrolling (`behavior: "smooth"` accepted, instant).
- Scrollbars, scroll snapping, `overflow: overlay`.
- Element-origin wheel (BiDi + `pointerMove` both refuse it).
- `Target.attachToBrowserTarget` — Veyra does not implement it;
  Playwright's `newCDPSession` cannot attach (§5.4). Pre-existing
  gap, out of M88 scope.
- A coloured canvas background (scrolls vs fixed) is a paint
  question, not a scroll one (§5.2).
- `scrollIntoView({ block: "nearest" })` on the DOCUMENT ancestor
  is exercised only via the CDP nearest/nearest path; the JS
  binding's document-ancestor path (long page + `scrollIntoView`
  on a below-fold element) has no gate — the group 5 window
  scroll covers the document offset, but not via siv.
- `DOM.scrollIntoViewIfNeeded` with `rect` (the `DOMRect`
  argument) is not implemented — Veyra ignores extra params;
  no gate passes one.
- Still no `DOMException` constructor (standing since M83/M84);
  scroll errors remain `TypeError`s with plain messages.

## §7. Parent verification (independent runs, `~/workspace/m88-logs-v/`, WIB)

Builds: `cargo build --offline` debug (20.86 s) + release (2 m 08 s), exit 0 both.

Unit (all match the builder): scroll lib **7/7**, scroll Boa **4/4**,
compositor **24/24** (the first parent run's `tail -2` caught the
doc-test line, 0 tests — the lib line is 24/24, re-checked by grep),
engine lib **7/7**, composite **6/6**, `dom_scroll` **2/2**, BiDi
input **7/7**, intersection **5/5**.

Gate 1 (parent's own runs): CDP **28 assertions + 1 setup OK line**
("wheel: container reset to 0", a real assertion the builder did
not count), exit 0, `{"ok":true}`; BiDi **22/22 + ALL OK**, exit 0.
Assertion lines were READ, not just tallied: rect y −100 exactly,
`elementFromPoint` finds #deep at the new position, center ±1
(scrollTop 475), no-arg `scrollIntoView` = start (550),
`getLayoutMetrics` visualViewport.offsetY 600, wheel deltaY 120 →
scrollTop 120, `scrollIntoViewIfNeeded` actually scrolled
(scrollTop 400) + detached node with the exact error string.
The two gates differ in count by design (CDP has group 7 +
getLayoutMetrics; BiDi has neither), so no eq-body identity
comparison applies across them; the shared groups' assertion
bodies were verified by reading the log lines above.

Battery (parent run, 08:38–09:03 UTC, ~24 min): default
**1392/0**, real-text **1412/0**, no-default **1392/0**, stub
**52/0**, true-no-default **71/47** (failure set byte-identical
to M87, diff empty), fuzz **2000/2000** slowest 12,215 µs,
M11 ✓✓. Cross-check: 1392+1412+1392+52+71 = **4319 passed** /
47 failed = M87 4275/47 + 44 — closes exactly (7 scroll lib × 4
phases + 4 Boa × 3 + 1 composite × 4). The builder's prediction
holds on the final tree: default and realtext read 1392/0 and
1412/0, the two pre-fix wheel-test states are gone.

Regressions (parent run): **91/91, fail=0**. Raw: **9/9**.
Gate 3: **23/23**. Probes (parent's own regression logs):
**11/11 both drivers**, `firstFailure: null` on all 11 sites
each; checklist flipped on both drivers:
`"typeof window.scrollTo":"function"` and
`"typeof Element.prototype.scrollIntoView":"function"`
(were `"undefined"`).

### §7.1 Code reads

- `scroll_into_view_offsets` (scroll.rs:388–414) read in full:
  pure, simulates the target rect shifting by −applied delta per
  ancestor, clamps each ancestor's new offset to [0, max], skips
  zero-delta ancestors. `align_delta` nearest arm is correct
  (top edge first when the target overflows, per the CSSOM View
  nearest rule).
- The §5.3 RefCell fix verified in `wheel_scroll`
  (lib.rs:5614–5627): the offset is copied out of `maps.info`
  and the borrow dropped before `apply_scroll`, with a comment
  naming the Gate 1 panic. The document branch reads
  `doc_offset` through a `Cell::get` (copy, no borrow). The
  no-hit/no-scrollable-ancestor fallback scrolls the document —
  correct browser behaviour.
- Document-scroll mechanism (option (b)) verified: `doc_offset`
  + `doc_max` on the Compositor, root layer `doc_offset` field,
  `build_layers(list, tree, doc_offset)` clamping non-scroll
  child layers to the shifted window while the root keeps the
  unshifted clamp, `rasterize_layer` translating top-level own
  items by −(bounds.origin + doc_offset) and (0,0) to children.
- `getLayoutMetrics` (server.rs:2645–2666) reads
  `metrics.scroll` for layoutViewport pageX/pageY,
  visualViewport offsetX/offsetY, and the css viewport fields —
  no hardcoded 0 remains on those paths.
- BiDi element-origin refusal intact: `saw_element_origin`
  still set at input.rs:668/740 and refused at :780, same
  message pattern as `pointerMove`.
- No `OnceLock` in the new scroll modules (only the
  no-statics comments); `install_scroll` sits after `css`
  (M87), before `xhr`, and the install-order comment was
  updated.

### §7.2 Adjudications

1. **The §5.1 layer-rebuild cost is accepted, and the plan's
   "one viewport re-raster" is retired.** The child-layer clamp
   gap was real (opacity child showed alpha 0 after a document
   scroll), and the fix — rebuild layers with the new window —
   is the only correct one given `finish_bounds` clamps
   non-scroll layers to the viewport. Container scrolls stay
   free; document scrolls now cost a layer rebuild + re-raster
   of the visible layers. No goto-timing regression was
   measured in M88 (no bench run in scope); M89–M90's
   measurement work will see the shipped number.
2. **The §5.2 white-fill drive-by is correct.** The canvas
   default is opaque white; a transparent bottom-of-window
   after a document scroll was a real visual bug (opacity child
   blended over transparent → alpha 128 instead of 255). The
   one test that encoded the transparent contract was updated
   openly, not silently.
3. **The builder's §5.4 reading of `scrollIntoView()` no-arg
   is right and the gate's first expectation was wrong.** The
   spec default is `block: "start"`; the engine's 550 is
   correct, the gate's 400 (nearest) was the bug. Same for the
   centering fixture: the first fixture made center unreachable
   (clamped to 400, correctly), the 400px tail fixed the
   fixture, not the engine.
4. **The two battery failures in the builder's run were
   pre-fix test states, not engine states.** Proven by the
   parent run on the final tree: 1392/0 and 1412/0, with the
   fixed wheel test passing in all three phases. No re-run of
   the builder's battery was needed; the parent's own run is
   the evidence.
5. **CDP gate's raw-WebSocket rewrite is a legitimate
   workaround, not a scope creep.** `Target.attachToBrowserTarget`
   is a real pre-existing gap (§6); the gate follows the proven
   `cdp-input-mouse.mjs` raw-WS pattern and exercises the same
   commands. The gap itself stays open and is NOT claimed
   fixed.

### §7.3 Open items carried forward (from §6, parent-confirmed)

Nested-scroll-container blit gap (pre-existing, unprobed —
a probe would settle it); `scroll` events; smooth scrolling;
scrollbars/snap/overlay; element-origin wheel;
`Target.attachToBrowserTarget`; coloured canvas background
(paint question); no JS-binding document-ancestor
`scrollIntoView` gate; `DOM.scrollIntoViewIfNeeded` `rect`
param ignored; still no `DOMException`. None blocks M88.

M88 is DONE. Next: M89 (TodoMVC diagnosis).
