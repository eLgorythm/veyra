# M88 Plan — Scrolling (Tier 1)

Milestone 9 of the finish-everything chain (El 2026-11-13 05:00; M79 PARKED, Bab IV EXCLUDED).
Parent audit: fresh, 2026-11-16, from the repo.

## §0. Decisions, in order — resolve FIRST, report in eval §1

### §0.1 Two scroll mechanisms, not one

Container scroll ALREADY exists in the engine and is
tested: `compute_overflow` (`layout.rs:891`) gives every
node an `overflow_size` + a `clip` when overflow-x/y is
hidden/scroll/auto; `collect_scroll_containers`
(`layer.rs:174`) makes a scroll layer iff the node has a
clip AND its overflow exceeds its content by > 0.01;
`ScrollState` clamps the offset to [0, max];
`set_scroll` sets the offset + damages the clip rect
(re-composite, never re-rasterize);
`Engine::scroll_node(node, x, y)` (`lib.rs:5279`)
exists and is tested
(`composite.rs:83`,
`engine_scroll_node_moves_pixels_without_rerasterizing`).
M88 wires the JS + driver surface to THIS machinery —
it does not rebuild it.

Document (window) scroll is the SECOND mechanism and
has NO home yet: the root has no clip (default
`overflow: visible`), so `collect_scroll_containers`
never makes a root scroll layer. The builder decides
where the document scroll offset lives — a `ScrollState`
on the root layer with the viewport as its clip, or a
dedicated document-scroll offset in `Engine` +
compositor — and records the choice in eval §1. The
gates prove it via `window.scrollY` + `Page.getLayoutMetrics`.

### §0.2 A scroll hook, following the existing hook pattern

There is NO JS→engine scroll path today: the bindings
have no scroll hook. M88 adds a `ScrollHook` in
`runtime.rs` next to `LayoutHook`/`StyleHook`/
`HitTestHook`, installed per-runtime by `Engine`:
scroll a node to (x, y) → bool, and read a node's
scroll state (offset x/y, max x/y, overflow size).
No statics, no `OnceLock` (M41/M42 isolation). The
hook is the ONLY way JS reaches `scroll_node`.

### §0.3 Rects MUST move when an ancestor scrolls

The geometry map (`dom.rs:273`, `refresh_geometry_map`)
is layout-space and is refreshed ONLY on layout
rebuild — `getBoundingClientRect` does NOT reflect
scroll offsets today, and `elementFromPoint` (same map)
doesn't either. Spec says rects are viewport-relative,
so Tier 1 requires rects to move: after a container
scrolls by 100, a descendant's rect y decreases by 100.
Candidate seams (builder picks one, records it): re-run
the geometry refresh on scroll with ancestor scroll
offsets applied during the tree walk (the walk IS the
ancestor chain — no parent pointers needed), or
subtract the offsets in the layout hook at call time.
The gate proves it (group 3), not the implementation.

### §0.4 Wheel input becomes real on both drivers

Both wheel paths exist and are REFUSED with the same
reason — "no scrolling" — so M88 removes the reason:
- CDP `Input.dispatchMouseEvent` `mouseWheel`
  (`server.rs:2955`) currently errors "unsupported
  operation". Becomes real: scrolls the scrollable
  container under the point by (deltaX, deltaY),
  clamped like `scroll_node`.
- BiDi `input.performActions` wheel source
  (`input.rs:689-746`) is validated fully, then refused
  ("wheel input is not supported"). Becomes real for
  `viewport` / `pointer` origins. Element origin stays
  refused with the same message pattern as `pointerMove`
  with an element origin ("resolve via
  `script.locateNodes` first") — Tier 2.

### §0.5 `scroll` events are NOT in Tier 1

The engine dispatches NO JS events on its own (M80
finding: no `DOMContentLoaded`/`load` to the page).
Firing `scroll` events after a scroll needs
engine→JS dispatch machinery that does not exist.
Tier 2, documented. No gate may assert a scroll event
fires.

### §0.6 Tier 1 floor (hard)

- JS: `window.scrollTo` / `scrollBy` / `scroll`
  (document scroll), `Element.scrollTo` / `scrollBy` /
  `scroll`, `Element.scrollIntoView` (options `block`:
  `start` | `center` | `end` | `nearest`, `inline` the
  same; `behavior` accepted and IGNORED — instant only),
  `scrollTop` / `scrollLeft` (get/set, clamped),
  `scrollHeight` / `scrollWidth` (read, = overflow
  size), `document.scrollingElement` (returns
  `documentElement`).
- CDP: `DOM.scrollIntoViewIfNeeded` becomes REAL
  (M27 no-op: "no scrolling, so everything is already
  in view" — that comment is now stale; scroll the
  ancestors to bring the node into view, keep the exact
  error strings for detached nodes); `Page.getLayoutMetrics`
  reports the document scroll offset in
  `visualViewport.offsetX/offsetY` and
  `layoutViewport.pageX/pageY` (currently hardcoded 0);
  `Input.dispatchMouseEvent` `mouseWheel` real (§0.4).
- BiDi: `input.performActions` wheel real for
  viewport/pointer origins (§0.4).
- Rects move with scroll (§0.3) — `getBoundingClientRect`
  and `elementFromPoint` both.
- `history.scrollRestoration` stays a stored attribute;
  fix its stale "no scrolling exists" comment
  (`bindings.rs:4655`) as a drive-by.

NOT in M88 (Tier 2+): `scroll` events; smooth scrolling
(`behavior: "smooth"` — accepted, instant); scrollbars
(no UI); scroll snapping; `overflow: overlay`;
`scrollIntoView` `block: "nearest"` beyond the basic
nearest rule is fine — it IS in Tier 1; element-origin
wheel; `visualViewport` `scroll` events.

## §1. Scope: Tier 1 floor (hard)

- Scroll hook (§0.2) + JS surface (§0.6) + document
  scroll mechanism (§0.1) + rect movement (§0.3) +
  CDP `scrollIntoViewIfNeeded` real +
  `getLayoutMetrics` offsets + CDP/BiDi wheel (§0.4).
- Pure-Rust `#[test]`s for the new wiring (hook
  behaviour, scrollIntoView math, clamping, max
  computation) where the code is pure; engine tests in
  `composite.rs` for the document-scroll mechanism.

NOT in M88: everything in §0.6's NOT list; no layout/
paint changes beyond the geometry-map/hook seam (§0.3);
no new crates.

## §2. Gates

`cdp-scroll.mjs` (`crates/veyra-devtools/tests/client/`) +
`puppeteer-scroll-bidi.mjs`
(`crates/veyra-bidi/tests/client/`), local fixtures only.

| Group | What |
| --- | --- |
| 1 | presence: `typeof window.scrollTo === 'function'`, `typeof window.scrollBy === 'function'`, `typeof Element.prototype.scrollIntoView === 'function'`, `document.scrollingElement === document.documentElement` |
| 2 | container scroll: fixture div 200×200 `overflow:auto`, inner 200×600; `scrollHeight` 600, `scrollWidth` 200; set `scrollTop = 100` → read back 100; set `scrollTop = 9999` → clamps to 400 (600−200); `scrollLeft` horizontal twin on a wide fixture (inner 600×200 → max 400) |
| 3 | rects move: child rect y before container scroll, scroll container by 100, rect y decreases by exactly 100; `elementFromPoint` at the child's new position finds the child |
| 4 | scrollIntoView: element below the fold in the container → `scrollIntoView()` → container `scrollTop` moves so the element's rect is inside the container's rect; `scrollIntoView({block:'center'})` centers it (rect center ≈ container center ±1) |
| 5 | window scroll: tall document (body 2000px) → `window.scrollTo(0, 500)` → `window.scrollY === 500` and `document.documentElement.scrollTop === 500`; `window.scrollBy(0, 100)` → 600; CDP gate additionally asserts `Page.getLayoutMetrics` `visualViewport.offsetY === 600` (BiDi gate asserts `scrollY` via evaluate — BiDi has no getLayoutMetrics) |
| 6 | wheel: CDP `Input.dispatchMouseEvent` `mouseWheel` (deltaY 120) over the container → `scrollTop` increases by 120; BiDi `page.mouse.wheel({deltaY: 120})` over the container → same (Puppeteer over BiDi uses `performActions` wheel) |
| 7 | CDP only: `DOM.scrollIntoViewIfNeeded` on a below-the-fold element returns success AND the container actually scrolled (assert `scrollTop > 0`); on a detached node it errors with the existing exact strings |

## §3. Tests

- Pure-Rust `#[test]`s for the hook + scrollIntoView
  math + clamping (where pure); engine tests for the
  document-scroll mechanism (§0.1).
- `crates/veyra-js/tests/scroll.rs`: Boa tests — scroll
  bindings throw `TypeError` without a hook (the
  `getBoundingClientRect` precedent), `scrollRestoration`
  stored attribute still works. Layout/scroll behaviour
  itself is gates-only (bare runtime has no layout hook).
- Grep both M81-lesson places for stale scroll-absence
  tests before and after the build (the M71 probe
  checklist expects `window.scrollTo` / `scrollIntoView`
  `"undefined"` today — the probe scripts themselves
  are NOT edited; their checklist lines flip inside the
  regression run). The M27 `scrollIntoViewIfNeeded`
  no-op tests in `integration.rs:2323-2359,3292-3296`
  assert success — they must be UPDATED to assert the
  scroll actually happens (or split: success + scrolled).

## §4. Verification baselines (M87 PARENT numbers — do NOT copy older ones)

Battery: default **1380**, real-text **1400**, no-default
**1380**, stub **45**, TND **70/47**, M11 ✓✓, fuzz
**2000/2000** (slowest 10,128 µs). Regressions baseline
**89 → 91** (two new gate scripts join the glob
automatically — verify the count). Raw **9/9**, Gate 3
**23/23**. Probes **11/11** both drivers.
Cross-check: new tests × 3 phases must close exactly
against the M87 sum (1380+1400+1380+45+70 = **4275/47**).

Eval: `docs/SCROLL_EVALUATION.md` (§§1–6 builder, §7 "[Parent fills in.]").

## §5. Driver + workflow rules (standing)

- Copy ALL FOUR drivers from `~/workspace/m87-logs-v/` into
  `~/workspace/m88-logs/` and update the hardcoded `L=` in EVERY one
  FIRST, then diff all of them against the previous milestone's before the
  first run (M80 lesson — a driver once overwrote the previous
  milestone's logs).
- Build the binary, not just the libraries (`cargo build --offline`, debug +
  release) before gates. Suites run SEQUENTIALLY; never a second full cargo
  run beside a live one. Each `muse.exec` is a fresh shell: prefix
  `export PATH="$HOME/.cargo/bin:$PATH"` AND `cd ~/workspace/veyra`.
- Gate scripts do NOT rebuild the binary. Gates run on an IDLE VM.
- Brevity guard: ALL long output to log files in `~/workspace/m88-logs/`;
  report back in ONE concise message: files changed, unit/gate/battery/
  regression/raw/Gate 3 numbers, deviations, open items. No pasted logs.
