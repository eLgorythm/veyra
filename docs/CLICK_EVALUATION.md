# M37 Evaluation — Full Click (`MouseEvent` + `getComputedStyle` + Hit-Test + CDP `Input`)

**Status: DIGAS** (implementation done by subagent; parent verification pending — see §7)
**Plan:** `docs/M37_PLAN.md`
**Date:** 2026-11-09

## §1. What was built

The full Playwright click path, end to end: the driver-side
actionability checks (`visible` / `enabled` / `stable` /
`non-inert`), `DOM.scrollIntoViewIfNeeded` (already existed —
M27, proven here, not rebuilt), `_clickablePoint`
(`DOM.getContentQuads`, M27), the hit-target interceptor
(`expectHitTarget`), and the real mouse events over CDP
`Input.dispatchMouseEvent`.

### JS (`crates/veyra-js/src/bindings.rs`, `runtime.rs`)

- **`MouseEvent`** — constructor `new MouseEvent(type, init?)`
  + prototype chaining to `Event.prototype` (never to
  `CustomEvent.prototype`, so `detail` is a NUMBER here).
  Accessors: `clientX`, `clientY`, `screenX`, `screenY`,
  `button`, `buttons`, `detail` (click count), `relatedTarget`.
  `screenX`/`screenY` default to the client coords when not
  given (plan §3.1). Calling without `new` is a `TypeError`;
  a missing type is a `TypeError`. A plain `Event` has no
  mouse fields (`undefined`, as in Chrome). `isTrusted` is
  NEVER set — constructor-made events are untrusted per spec.
- **`window.getComputedStyle(element, pseudo?)`** — a SNAPSHOT
  of the element's computed style (never live, like
  `attributes` in M29), read through a new `StyleHook` in
  `HostState`. CamelCase accessors for the seven driver-read
  props (`display`, `visibility`, `cursor`, `transform`,
  `opacity`, `borderLeftWidth`, `borderTopWidth`) +
  `getPropertyValue(name)` (kebab-case, lowercased). Values
  serialize via `CssValue::to_css()`; per-side border widths
  are derived from the `border-width` value (CSS 1–4 value
  rules; `thin`/`medium`/`thick` → 1px/3px/5px). A non-null,
  non-`""` pseudo returns an EMPTY declaration (Veyra computes
  no pseudo style). A non-Element argument is a `TypeError`.
  Without a style hook the bare runtime throws a `TypeError`
  (never guessed values).
- **`document.defaultView`** — read-only getter on Document,
  the same object as `window` (`window ===
  document.defaultView` is `true` by construction).
- **`Element.checkVisibility(options?)`** — walks self +
  ancestors through the style hook. Default (no options):
  `false` when any of them is `display: none`. With
  `checkVisibilityCSS: true`, `visibility: hidden` /
  `collapse` also hides; with `checkOpacity: true`,
  `opacity: 0` also hides. `content-visibility` is NOT
  modeled by the engine, so it is never checked. Without a
  hook: `TypeError`.
- **`document.elementFromPoint(x, y)` /
  `elementsFromPoint(x, y)`** — via a new `HitTestHook` in
  `HostState`. Non-finite coords → `null` / `[]` (not a
  throw — Chrome returns `null` for a point outside the
  viewport). Without a hook: `TypeError`.
- **`BoaRuntime::dispatch_mouse_event(node, type, init)`** —
  builds the event directly from a `MouseEventInit` (no
  `eval`), dispatches through the ONE walk
  (`dispatch_event_at_node`, M28), drains staging. The stub
  (no-`js`) build falls back to the Rust-only plain-event
  dispatch (coords/button/`detail` have no observer there —
  the listeners still run). `MouseEventInit` is
  `Clone + Default`.
- `EventState::new(event_type, bubbles, cancelable, composed)`
  is now the single construction point (mouse fields default
  0/`null`); the three literal construction sites were
  updated to it.

### Engine (`crates/veyra-engine-api/src/lib.rs`, `dom.rs`)

- **`dom::hit_test(map, root, x, y) -> Vec<NodeRef>`** —
  DFS pre-order over the DOM against the M35 geometry map:
  candidates are elements whose border box contains the
  point (half-open: the right/bottom edge belongs to the
  neighbour), zero-area rects excluded, text nodes never
  targets; sorted deepest-first, ties by later document
  order (the paint-order approximation for non-positioned
  content — `z-index`, transforms and overflow clipping are
  NOT modeled).
- **`style_snapshot: Rc<RefCell<HashMap<usize,
  Rc<ComputedStyle>>>>`** — populated inside
  `computed_styles()` at rebuild time (one `Rc::clone` per
  element — the SAME `Rc` the style map owns, not a copy of
  the ~72-entry map), cleared in `setup_js` (new document →
  empty until the first style pass). The style hook and the
  hit-test hook are installed in `setup_js` beside the M35
  layout hook.
- **`Engine::element_from_point` /
  `elements_from_point`** — layout first when dirty (the
  `layout_before_js` pattern), then the hit-test.
- **`Engine::dispatch_mouse_event(kind, x, y, button,
  buttons, click_count)`** — layout refresh → hit-test → no
  target → Ok/no event (Chrome dispatches no element event
  for an empty point either). Per kind: `Moved` → one
  `mousemove` (`detail` 0); `Pressed` → one `mousedown`
  (`detail` = click_count); `Released` → `mouseup`, then
  `click`, then `dblclick` when `click_count >= 2` (Chrome's
  behaviour for the second press/release). `screen_x` /
  `screen_y` = x/y. No focus change (no focus model).
  `MouseEventKind` enum (`Moved` / `Pressed` / `Released`)
  is exported from the engine-api.

### DevTools (`crates/veyra-devtools/src/actor.rs`, `server.rs`)

- **`EngineCommand::DispatchMouseEvent`** + handler in
  `engine_thread_main` (switch tab, call the engine, reply
  `()`) + `EngineActor::dispatch_mouse_event`.
- **`Input.dispatchMouseEvent`** arm: `type`
  `mouseMoved`/`mousePressed`/`mouseReleased` → kind;
  `mouseWheel` → error `"unsupported operation"` (no
  scrolling); any other `type` → error `"unknown mouse event
  type: {t}"`; `button` `left`=0/`middle`=1/`right`=2/
  `none`=0 (default), `back`/`forward` → error
  `"unsupported operation"` (no navigation history), other
  → `"unknown mouse button: {b}"`; `buttons` (CDP bitmask,
  passed through as-is — Playwright already sends the
  post-state mask), `clickCount` (default 1); `modifiers` +
  `force` accepted then IGNORED (no keyboard state).
  `Input.dispatchTouchEvent`, `Input.dispatchKeyEvent`,
  `Input.insertText` stay `unknown method` (keyboard/touch
  are separate milestones).

### Tests

- `crates/veyra-js/tests/mouse_event.rs` — 10 tests.
- `crates/veyra-js/tests/computed_style.rs` — 8 tests (real
  cascade: `StyleEngine::new()` + author sheets +
  `compute(&doc)` + `set_style_hook`).
- `crates/veyra-js/tests/element_from_point.rs` — 5 tests
  (hand-rolled hit-test hook; the engine's real hit-test is
  covered by the engine-api + devtools tests).
- `crates/veyra-engine-api/tests/hit_test.rs` — 4 tests
  (real geometry map: deepest wins, topmost-first order,
  `dispatch_mouse_event` click/dblclick, empty point noop).
- `crates/veyra-devtools/tests/integration.rs` — 7 new tests
  (`input_dispatch_mouse_event_*` ×6 +
  `dom_scroll_into_view_if_needed_ok`).
- Gate scripts: `crates/veyra-devtools/tests/client/
  playwright-click.mjs` (Gate 1, 7 steps),
  `cdp-input-mouse.mjs` (Gate 2, 6 steps).
  `playwright-dom-mo.mjs` and `playwright-stable.mjs` were
  NOT modified.

## §2. Driver evidence (playwright-core 1.65.0, re-verified)

- `_retryPointerAction` → `_performPointerAction`:
  `checkElementStates(node, ["visible","enabled","stable",
  "non-inert"])` → `DOM.scrollIntoViewIfNeeded` →
  `_clickablePoint` (`DOM.getContentQuads`) →
  `_checkFrameIsHitTarget` (main frame returns directly) →
  `injected.setupHitTargetInterceptor(node, "mouse", hitPoint,
  trial)` → `action.perform` → `page.mouse.click` →
  `RawMouseImpl` `Input.dispatchMouseEvent` (`mouseMoved`,
  then `mousePressed` + `mouseReleased` per `clickCount`).
  `dblclick` = the same loop with `clickCount` 1..2.
- `setupHitTargetInterceptor` (verified from
  `coreBundle.js`): the preliminary
  `expectHitTarget(hitPoint, element)` runs FIRST — it calls
  `document.elementsFromPoint` + `document.elementFromPoint`,
  the `getComputedStyle(singleElement).display === "contents"`
  branch, then walks the hit element up via
  `parentElementOrShadowHost` until the target. The installed
  listener IGNORES non-trusted events without the
  `__pwTrustedSynthetic` marker (`!event.isTrusted &&
  !event.__pwTrustedSynthetic → return`) and `stop()` returns
  `result || "done"` — so Veyra's untrusted synthetic events
  pass the interceptor WITHOUT any faked `isTrusted`.
  `isTrusted` is never faked.
- `computeBox` reads `style.cursor`, `style.display`
  (contents check + inline check),
  `isElementStyleVisibilityVisible` →
  `element.checkVisibility()` + `style.visibility !==
  "visible"`, then `getBoundingClientRect()` width/height >
  0. `getElementComputedStyle` returns real style ONLY when
  `ownerDocument.defaultView` exists — the M35 trap, now
  proven by Gate 1 step 7: all three landed together.
- `isNativelyDisabled`: `BUTTON`/`INPUT`/`SELECT`/
  `TEXTAREA`/`OPTION`/`OPTGROUP` + `hasAttribute("disabled")`
  (Veyra has it), or `closest("OPTGROUP[DISABLED]")` (M36),
  or `closest("FIELDSET[DISABLED]")` + `querySelector(":scope
  > LEGEND")` + `legend.contains(el)` — the last two are NOT
  in Veyra (`:scope`, `Node.contains`): elements inside a
  `<fieldset disabled>` (except the first legend) hit an
  injected-evaluation throw, NOT "not enabled". The gate
  fixture avoids it (recorded in §6).

## §3. Design decisions (deviations from the plan, with reasons)

1. **Style snapshot instead of installing
   `Engine::computed_style_for` directly.** The plan §3.1
   says "install `Engine::computed_style_for` directly as
   hook" — that is UNIMPLEMENTABLE as written:
   `computed_style_for(&mut self, ...)` takes `&mut self`
   and the hook is `Rc<dyn Fn(&NodeRef) -> ...>`, which
   cannot hold a `&mut Engine`. The snapshot map (populated
   in `computed_styles()`, cleared in `setup_js`) is the
   same pattern as the M35 geometry map. Same staleness
   semantics: a DOM mutation inside one evaluate is visible
   only after the next layout.
2. **`StyleHook` returns `Option<Rc<ComputedStyle>>`** (not
   `Option<ComputedStyle>`): a per-call clone of the
   ~72-entry map would be pure overhead; the `Rc` is the
   same one the style map owns.
3. **`cursor` is unmodeled → `""`.** `PropertyId` has NO
   `Cursor` (plan §3.1 audit) — the author rule `cursor:
   pointer` is dropped by the CSS parser and
   `getComputedStyle(el).cursor` is honestly `""`. (The
   computed-style test first asserted `"pointer"` and failed;
   the test was corrected to the honest value, not the
   engine.)
4. **`getPropertyValue` serializes whatever the cascade
   computed** — not just the seven camelCase props. `color`
   IS a modeled property, so `getPropertyValue('color')` on
   an element with no color rule is the initial `"#000000"`,
   not `""`. Only properties the engine does not model at
   all serialize to `""`. (Same story: the test first
   asserted `""` and was corrected.)
5. **`init_number` fix (real bug found by a test).** The
   first version returned `NaN` for an absent init member
   (`ToNumber(undefined)` is `NaN`, not an error), so the
   `screenX` → `clientX` default never fired — caught by
   `mouse_event_screen_defaults_to_client`. Now: absent /
   `undefined` / `null` → default; a present value is
   `ToNumber`-converted (a `NaN` stays a `NaN`, as in
   Chrome).
6. **Detached-node `getComputedStyle` → initial values**
   (not a throw, not empty). A detached element has no
   style-map entry; the binding falls back to
   `initial_value()` per property. Chrome would apply UA
   rules on top — Veyra does not compute them on demand.
7. **Hit-test ties → last in document order.** The deepest
   element wins; among equal-depth hits the LAST in
   document order wins (later siblings paint above earlier
   ones for non-positioned content).
8. **`buttons` is passed through as-is** (the CDP bitmask;
   Playwright already sends the post-state mask).
   `detail` is `click_count` for press/release, 0 for move.
9. **No `isTrusted` faking anywhere** — see §2. The
   driver's interceptor ignores Veyra's untrusted events
   and returns `"done"`.

## §4. Test results (subagent's own runs)

All suites run SEQUENTIALLY (4 cores; parallel runs cause
timing flakes). Baselines post-M36: default 674, real-text
694, no-default 674, paint 40, bidi 28, devtools 73, stub 9,
window 20, node_dispatch 12, node_global 12, raf_rect 9,
matches_closest 8; fuzz 2000/2000, 0 panics. New tests in
M37: +10 mouse_event, +8 computed_style, +5
element_from_point, +4 hit_test, +7 devtools integration
= +34.

| Suite | Command | Result |
|---|---|---|
| default | `cargo test --offline` | **708/708, exit 0, 0 warnings** |
| real-text | `cargo test --offline --features veyra-layout/real-text,veyra-paint/real-text` | **728/728, exit 0** |
| no-default | `cargo test --offline --no-default-features` | **708/708, exit 0** (16 warnings, all the known pre-existing veyra-cli fuzz-helper dead-code warnings) |
| paint (real-text) | `cargo test -p veyra-paint --features real-text` | **40/40** |
| bidi | `cargo test -p veyra-bidi` | **28/28** |
| devtools | `cargo test -p veyra-devtools` | **80/80** (lib 5 + integration 75) |
| stub | `cargo test -p veyra-js --no-default-features` | **9/9** |
| window_events | `cargo test -p veyra-js --test window_events` | **20/20** |
| node_dispatch | `cargo test -p veyra-js --test node_dispatch` | **12/12** |
| node_global | `cargo test -p veyra-js --test node_global` | **12/12** |
| raf_rect | `cargo test -p veyra-js --test raf_rect` | **9/9** |
| matches_closest | `cargo test -p veyra-js --test matches_closest` | **8/8** |
| mouse_event | `cargo test -p veyra-js --test mouse_event` | **10/10** |
| computed_style | `cargo test -p veyra-js --test computed_style` | **8/8** |
| element_from_point | `cargo test -p veyra-js --test element_from_point` | **5/5** |
| hit_test | `cargo test -p veyra-engine-api --test hit_test` | **4/4** |
| fuzz (release) | `./target/release/veyra fuzz --iterations 2000 --seed 42` | **2000/2000, 0 panics** (slowest 1,497 µs #1710) |
| M11 hashes | `cargo test -p veyra-style --lib m11_style_hashes_unchanged` + `cargo test -p veyra-layout --lib m11_geometry_hashes_unchanged` | **both ok** (byte-identical) |

No test failed in any suite; no known flake fired in this
battery (the known `m12_probe_layouts_stay_out_of_phases` /
`measurer_counters_add_up` / `microbenchmark_split_sane`
flakes all passed first try in the real-text run).

**Invocation note (real-text).** The first real-text run
used only `--features veyra-layout/real-text` and reported
723 — 5 short of 694+34=728. The missing 5 are the
`veyra-paint` real-text tests: `veyra-paint` has its own
`real-text` feature (`real-text =
["veyra-layout/real-text", "dep:fontdb", "dep:rustybuzz"]`,
`crates/veyra-paint/Cargo.toml:17`) adding 5 tests (lib 8→9,
integration 35→40 total), and the layout-only flag does NOT
enable it. Re-running with BOTH features
(`veyra-layout/real-text,veyra-paint/real-text`) gave the
correct **728/728**. The correct real-text invocation is the
two-feature one; the 723 run is superseded, not a
regression. Raw logs: `~/workspace/m37-logs/test-default.txt`,
`test-real-text.txt`, `test-no-default.txt`,
`test-suites-small.txt`, `test-suites-js.txt`,
`build-release.txt`, `build-debug.txt`, `fuzz.txt`.

## §5. Gates

### Gate 1 — `playwright-click.mjs` (Playwright 1.65.0 over CDP)

All 7 steps GREEN, exit 0:

```
[playwright-click] locator.click OK: count=1
[playwright-click] mouse.click OK: centre={"x":100,"y":50} count=2
[playwright-click] dblclick OK: count=4
[playwright-click] inner.click OK: count=5
[playwright-click] hover OK
[playwright-click] disabled.click throws "not enabled" OK
[playwright-click] hidden.click throws "not visible" OK
{"ok":true,"count":"5"}
```

Step 7 (`hiddenBtn` → "not visible") is the proof the §2
trio works: `display:none` is detected ONLY because
`defaultView` + `checkVisibility` exist.

### Gate 2 — `cdp-input-mouse.mjs` (raw CDP)

`{"ok":true}`, exit 0 — move → press → release dispatches
`mousemove` + `click` with the point / left button /
`detail` 1; `clickCount: 2` adds `dblclick`; an empty point
dispatches nothing and succeeds; `mouseWheel` errors
`"unsupported operation"`; an unknown type errors;
`DOM.scrollIntoViewIfNeeded` on the laid-out `#btn`
succeeds.

### Regression

- `playwright-dom-mo.mjs` (NOT modified): exit 0,
  byte-identical —
  `{"ok":true,"text":"Target text","liCount":3,"lateText":"Late text","box":{"x":0,"y":0,"width":200,"height":100},"hiddenBox":null}`.
- `playwright-stable.mjs` (NOT modified): exit 0,
  byte-identical — `waitForElementState(stable)` OK, rect
  200×100, rAF ts numeric, `performance.now()` increases.

## §6. Known gaps & deviations (recorded, not hidden)

- **UA sheet has no rule for `button` (pre-existing M2
  gap, found by Gate 2).** A bare `<button>` is `display:
  inline` (the initial value) and ignores `width`/`height`:
  the probe showed `#btn` with inline `width:200px;
  height:100px` laying out at 64×19.2 (content size) instead
  of 200×100. Chrome's UA sheet makes `button`
  `inline-block`. The gate fixtures set `display:block`
  explicitly on their buttons. The click path itself does
  not depend on this (the driver clicks the real rect either
  way), so it is NOT fixed in M37 — it is a layout/UA-sheet
  milestone candidate.
- **`DOM.resolveNode` by `objectId` is broken (pre-existing
  M27 bug, found by Gate 2).** The server arm discards the
  `objectId` (`let (node_id, backend_node_id, _) =
  Self::dom_ids(params)?`) and the engine errors with "no
  nodeId, backendNodeId or objectId given". Resolving by
  `nodeId`/`backendNodeId` works (M34 gate). NOT fixed in
  M37 — Gate 2 step 6 uses `DOM.getDocument` instead.
- **`<fieldset disabled>`**: `belongsToDisabledFieldSet`
  needs `:scope` + `Node.contains`, neither in Veyra — an
  injected evaluation throws instead of "not enabled".
  Gate fixture avoids it.
- **`display: contents` + text visibility** still need
  `document.createRange` (not present).
- **`getComputedStyle` is a snapshot** (not live);
  unmodeled props → `""`; pseudo-element → empty
  declaration.
- **Hit-test is a paint-order approximation** (deepest,
  ties → last in document order); `z-index`, transforms and
  overflow clipping are NOT modeled.
- **No focus changes**, no `mouseover` / `mouseenter` /
  `mouseout` / `mouseleave`, no `PointerEvent` (pages
  listening for `pointerdown` receive no event from Veyra
  Input), no `contextmenu` (right click: mousedown/mouseup
  only).
- **Keyboard** (`dispatchKeyEvent` / `insertText` / `fill` /
  `type`) and **touch** are separate milestones.
  `mouseWheel` → error (no scrolling).
- **No `isTrusted` faking** — by design (§2).

## §7. Parent verification

Semua angka di bawah adalah hasil run saya sendiri (log di
`/tmp/m37-v-*.txt`); angka subagent di §4–§6 saya pakai
hanya sebagai pembanding, bukan sebagai bukti.

**Kode (dibaca, bukan dipercaya):** scope bersih — hanya
file yang tercantum di laporan subagent yang berubah
(`find -newermt` sesudah 02:14 WIB). Saya baca: `hit_test`
(dom.rs:341 — DFS, elemen saja, rect nol dikecualikan,
interval setengah-terbuka, sort depth desc lalu order desc),
`Engine::dispatch_mouse_event` (lib.rs:904 — Moved →
`mousemove`, Pressed → `mousedown`, Released → `mouseup`
+ `click` + `dblclick` bila `click_count >= 2`;
`after_js()` sesudahnya), `BoaRuntime::dispatch_mouse_event`
(runtime.rs:1598 — bangun `EventState` + wrap dengan
`__mouse_event_proto`, lalu `dispatch_event_at_node` M28 —
TIDAK ADA propagation walk kedua), `element_from_point`/
`elements_from_point` (lib.rs:857 — `layout_before_js()`
dulu, non-finite → kosong), `init_number` (bindings.rs:458
— absen/null → default, bukan NaN), dan arm
`Input.dispatchMouseEvent` di server.rs. Semua sesuai plan
§3, kecuali deviasi yang saya terima di bawah.

**Baterai penuh (run saya, sekuensial):** default **708/
708, exit 0, 0 warning**; real-text **728/728, exit 0,
0 FAILED** (percobaan pertama, tanpa flake); no-default
**708/708, exit 0**; paint **40/40**; BiDi **28/28**;
DevTools **80/80**; stub **9/9**; window **20/20**;
node_dispatch **12/12**; node_global **12/12**; raf_rect
**9/9**; matches_closest **8/8**; mouse_event **10/10**;
computed_style **8/8**; element_from_point **5/5**;
hit_test **4/4**; fuzz release **2000/2000, 0 panics**
(slowest 2.174 µs #1932, run saya); M11 hash
**byte-identik** (kedua tes ok).

**Koreksi invokasi real-text (diterima):** catatan eval §4
benar — `cargo test --features veyra-layout/real-text`
SAJA memberi 723 (5 tes `veyra-paint/real-text` tidak
aktif). Invokasi workspace-level saya (`--features
real-text`, seperti M36) memberi **728/728** karena
mengaktifkan keduanya. Angka M36 (694) tetap sah dengan
invokasi yang sama. Pelajaran yang dicatat: invokasi
real-text yang kanonik adalah workspace-level
`--features real-text`, bukan per-crate.

**Gate 1 (run saya): HIJAU, exit 0,
`{"ok":true,"count":"5"}`** — locator.click → 1,
mouse.click → 2, dblclick → 4, inner.click → 5, hover OK,
disabled throw "not enabled", hidden throw "not visible".
**Gate 2 (run saya): `{"ok":true}`, exit 0. Regresi (run
saya): `playwright-dom-mo.mjs` exit 0 byte-identik M34/M35;
`playwright-stable.mjs` exit 0 byte-identik M36. Tidak ada
server stray.**

**Deviasi dari plan — DITERIMA (semua sudah di eval §3,
saya verifikasi alasannya):** (1) `StyleHook` mengembalikan
`Option<Rc<ComputedStyle>>`, bukan memasang
`computed_style_for` langsung — memang tidak bisa
(`&mut self` tidak bisa jadi `Rc<dyn Fn>`); pola sama
dengan geometry map M35. (2) `cursor` → `""`
(`PropertyId` memang tidak punya `Cursor` — saya cek);
`getPropertyValue('color')` = initial `"#000000"`, bukan
`""` — ini LEBIH jujur daripada `""` (properti dimodelkan
dengan initial value), saya terima sebagai perbaikan atas
plan §3.1. (3) Bug `init_number` (NaN untuk member absen)
diperbaiki dengan tes yang menangkapnya. (4) Detached node
→ initial values (sesuai Chrome). (5) `isTrusted` TIDAK
PERNAH di-fake — saya verifikasi dari driver: interceptor
mengabaikan event untrusted tanpa marker dan `stop()` →
`"done"`.

**Dua bug pre-existing — DIVERIFIKASI OLEH SAYA DARI
SOURCE, sengaja TIDAK diperbaiki di M37 (di luar scope,
bukan disembunyikan):**
1. **UA sheet tanpa aturan `button`** (computed.rs:82–87 —
   ada `img { display: inline-block; }`, tidak ada
   `button`): bare `<button>` = `display: inline`,
   mengabaikan `width`/`height` (Chrome: `inline-block`).
   Fixture Gate 1 jujur soal ini: `#btn` diberi
   `style="display:block;width:200px;height:100px"`
   eksplisit + komentar di header script. Kandidat
   milestone perbaikan UA sheet.
2. **`DOM.resolveNode` by `objectId` rusak** (M27-era):
   `dom_ids` (server.rs:962) mem-parse `objectId` dengan
   benar, tapi arm `resolveNode` (server.rs:1895)
   membuangnya (`let (node_id, backend_node_id, _)`) dan
   memanggil `dom_resolve_node` tanpa objectId — padahal
   engine `dom_resolve_target` (dom.rs:404) MENDUKUNG
   objectId. Panggilan dengan objectId saja → error "no
   nodeId, backendNodeId or objectId given". Perbaikan
   satu baris + satu tes; kandidat milestone berikutnya,
   BUKAN drive-by di sini karena bukan jalur M37.

**Keputusan DONE:** M37 **DONE** — kriteria §7 plan
terpenuhi penuh (Gate 1 + Gate 2 hijau, regresi hijau,
baterai hijau, fuzz + M11 identik).

## §9. Files changed

**Source (8 files):**
- `crates/veyra-js/src/bindings.rs` — `MouseEvent`
  (proto + constructor), `window.getComputedStyle`,
  `document.defaultView`, `Element.checkVisibility`,
  `document.elementFromPoint`/`elementsFromPoint`,
  computed-style helpers (`computed_prop_string`,
  `border_side_width`, `computed_style_object`,
  `parse_visibility_options`), `EventState::new`,
  `value_to_node`, `init_number`, `mouse_num_getter`;
  `Cargo.toml` — direct `veyra-css` dependency (for
  `CssValue` in `border_side_width`).
- `crates/veyra-js/src/runtime.rs` — `StyleHook`,
  `HitTestHook`, `MouseEventInit` (+ `Default`),
  `HostState.style_hook` / `hit_test_hook`,
  `set_style_hook` / `set_hit_test_hook`,
  `BoaRuntime::dispatch_mouse_event` (+ stub fallback);
  `lib.rs` — re-exports.
- `crates/veyra-engine-api/src/dom.rs` — `hit_test` free
  function.
- `crates/veyra-engine-api/src/lib.rs` —
  `style_snapshot`, `MouseEventKind`, hook installation in
  `setup_js`, `element_from_point` /
  `elements_from_point`, `dispatch_mouse_event`,
  re-exports.
- `crates/veyra-devtools/src/actor.rs` —
  `EngineCommand::DispatchMouseEvent` + handler +
  `EngineActor::dispatch_mouse_event`.
- `crates/veyra-devtools/src/server.rs` —
  `Input.dispatchMouseEvent` arm.

**Tests (5 files):**
- `crates/veyra-js/tests/mouse_event.rs` (new, 10 tests),
  `computed_style.rs` (new, 8 tests),
  `element_from_point.rs` (new, 5 tests).
- `crates/veyra-engine-api/tests/hit_test.rs` (new, 4 tests).
- `crates/veyra-devtools/tests/integration.rs` (+7 tests).

**Gate scripts (2 new files):**
- `crates/veyra-devtools/tests/client/playwright-click.mjs`
  (Gate 1), `cdp-input-mouse.mjs` (Gate 2).

**Docs:** this file (new); `DEVTOOLS_EVALUATION.md` §3.17,
`ENGINE_DECISIONS.md` §46, `ARCHITECTURE.md` §3.41,
`ROADMAP.md`, `COMPATIBILITY.md`, `JS_EVALUATION.md`
(updated).

**Not changed:** `playwright-dom-mo.mjs`,
`playwright-stable.mjs`, M11 hashes, WPT baseline,
`~/MEMORY.md`.
