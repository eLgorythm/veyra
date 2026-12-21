# M40 Evaluation — Touch (`Touch` / `TouchEvent` + `Input.dispatchTouchEvent` + touch emulation)

## §1. What was built

Touch input end to end, from the JS constructors to the
Playwright tap:

- **veyra-js** — `Touch` (global constructor, standalone
  prototype, NOT an `Event`), `TouchEvent` (global
  constructor, prototype chains to `Event.prototype` — no
  `UIEvent`, M38-consistent), and a minimal `navigator` with
  exactly one property, `maxTouchPoints`. New runtime
  methods: `BoaRuntime::dispatch_touch_event` (real impl +
  `js`-off stub impl) and `BoaRuntime::set_max_touch_points`.
- **veyra-engine-api** — `Engine::dispatch_touch_event`
  (active-touch tracking + the compatibility mouse sequence
  via the M37 path) and `Engine::set_touch_emulation`.
  New public types: `TouchEventKind`, `TouchPointInput`.
- **veyra-devtools** — the `Input.dispatchTouchEvent` arm
  (real), `Emulation.setTouchEmulationEnabled` flipped from
  error to success, and a **minimal `Target.createBrowserContext`**
  (+ `disposeBrowserContext`, context-tagged
  `Target.createTarget`) — see §3, deviation D1. This is the
  piece the plan assumed existed and did not.
- **veyra-core** — `Tab::browser_context_id` + `Browser::new_tab_in_context`
  (the tag the context work hangs on; the engine is otherwise
  untouched).

## §2. Driver evidence (playwright-core 1.65.0, re-verified)

All of the following were re-read from `coreBundle.js`
during M40 (not copied from the plan):

- `RawTouchscreenImpl.tap` sends two CONCURRENT
  `Input.dispatchTouchEvent` in one `Promise.all` + a
  `progress.race`, both MUST succeed: `touchStart {
  touchPoints: [{x, y}] }` (only x,y — no id/radius/force)
  then `touchEnd { touchPoints: [] }` (EMPTY — "end the
  active touches").
- `locator.tap()` funnels through the SAME `Touchscreen.apiTap`
  as `page.touchscreen.tap` (`perform: (progress, point) =>
  this._page.touchscreen.tap(...)`); both go through the
  actionability path (`visible`, `enabled`, `stable`,
  `non-inert`) + `DOM.scrollIntoViewIfNeeded` +
  `_clickablePoint` + `setupHitTargetInterceptor` (tap set
  `{"pointerdown", "pointerup", "touchstart", "touchend",
  "touchcancel"}`).
- **`Touchscreen.apiTap` gates on the context OPTIONS**
  (`if (!this._page.browserContext._options.hasTouch)
  throw ... "hasTouch must be enabled on the browser context
  before using the touchscreen."`) — NOT on the live
  emulation state. Enabling emulation over CDP does NOT flip
  this check.
- `browser.newContext({ hasTouch: true })` calls
  `Target.createBrowserContext { disposeOnDetach: true }`,
  then `context.initialize()` (which sends
  `Browser.setDownloadBehavior` — already armed — plus the
  base init), then `context.newPage()` calls
  `Target.createTarget { url: "about:blank",
  browserContextId }`. The hasTouch page init sends
  `Emulation.setTouchEmulationEnabled { enabled: true }`
  (awaited, `Promise.all`).
- The injected `dispatchEvent` "touch" case has two branches:
  if `document.createTouch` exists it uses
  `createTouch`/`createTouchList`; else (the Veyra branch)
  it maps each touch dict through `new Touch({...t, target:
  t.target ?? node})` for `touches`/`targetTouches`/
  `changedTouches`, then `new TouchEvent(type, eventInit)`.
  With no init, the lists are `undefined` → empty arrays.

## §3. Design decisions (deviations from the plan, with reasons)

**D1 — `Target.createBrowserContext` built (minimal), plan
§5 step 5's premise was wrong.** The plan assumed
`browser.newContext({ hasTouch: true })` "just works". It
does not: the driver needs `Target.createBrowserContext`
(which the plan lists as a separate future milestone), and
the tap itself is gated on the context options (§2), so the
subagent's first workaround — a CDP session on the default
context sending `Emulation.setTouchEmulationEnabled` — was
proven INSUFFICIENT (Gate 1 failed with "hasTouch must be
enabled..." before sending anything). M40 therefore added
the minimal honest version: `Target.createBrowserContext`
mints `ctx-N` (counter in `ServerState`, shared across
connections), `Target.createTarget` accepts an optional
`browserContextId` (unknown id → honest error), tabs carry
the tag (`Tab::browser_context_id`, `Browser::new_tab_in_context`),
`TargetInfo` reports it (`page_in_context`), and
`Target.getBrowserContexts` lists `["default", ...created]`;
`Target.disposeBrowserContext` closes the context's tabs
and forgets the id (unknown id / the default context → honest
error; a tab that cannot close — the engine's last-tab guard
— keeps the context listed and the call errors). **The
deviation inside the deviation: contexts share the engine —
no cookie/storage/tab isolation.** The id is real, targets
are really tagged and routed by it, and the tap path is
real; isolation is NOT implemented and must not be claimed.
Full isolation stays the `browser.createUserContext`
milestone. Files: `crates/veyra-core/src/tab.rs`,
`crates/veyra-core/src/browser.rs`,
`crates/veyra-devtools/src/protocol.rs`,
`crates/veyra-devtools/src/actor.rs`,
`crates/veyra-devtools/src/server.rs`.

**D2 — Unknown-type check lives at the server arm only.**
The engine takes a typed `TouchEventKind` enum, so plan
§4's engine-test line "unknown type → error" cannot live in
`crates/veyra-engine-api/tests/touch.rs`; it is covered by
the devtools integration test
`input_dispatch_touch_event_unknown_type_errors` and Gate 2
`cdp-touch.mjs` step 4 instead.

**D3 — Mouse compat: once per tap, first finger, deterministic.**
When the active set becomes empty on `touchEnd`, exactly ONE
mouse sequence runs, at the first ending touch whose start
AND end were both uncancelled. "First" = lowest `identifier`
(`ending` is sorted by id — an empty `touchEnd` would
otherwise leave the order to `HashMap` iteration). Chrome
generates compatibility mouse events from the first touch
only; the sort makes Veyra match that deterministically.

**D4 — `touchStart` for an already-active id replaces the
entry** (fresh point, fresh cancel state). Documented; no
Chrome reference behaviour was asserted.

**D5 — A point with no hit target is skipped entirely**
(never tracked, never dispatched) — the M37 mouse
empty-point rule, applied to touch.

**D6 — `TouchEvent` init dicts are converted loosely.**
Plain-dict entries in `touches`/`targetTouches`/
`changedTouches` are accepted and converted via the `Touch`
constructor; Chrome throws for a non-`Touch` entry. The
driver's injected `dispatchEvent` maps dicts through `new
Touch(...)` first, but page code passing raw dicts still gets
working touches instead of a throw. Recorded deviation.

**D7 — `touches` / `targetTouches` / `changedTouches` are
plain JS Arrays** (no `TouchList`, no `.item()`), built fresh
on every read from the `EventState` lists (M23 precedent).
`Touch` objects are NOT identity-stable across reads.

**D8 — `composed` is stored but unobserved.** `EventState.composed`
has no getter on `Event.prototype` (M24); `new
TouchEvent(...)` accepts and stores it, but it cannot be read
back from JS. The test asserts `bubbles`/`cancelable` only.

**D9 — `navigator` has ONLY `maxTouchPoints`.** No
`userAgent`, no `platform`, no other property — never fake
them. Value `0` when emulation is off, `N` when on
(default `1`).

**D10 — `pageX/Y == clientX/Y`, `screenX/Y == clientX/Y`**
(no scrolling, no window offset). `Touch` `target` is
REQUIRED (missing → TypeError, per spec), as is
`identifier`.

**D11 — Two stale Gate 2 assertions in OTHER milestones'
scripts were updated** (their steps recorded a gap that a
later milestone closed; leaving them would make those gates
fail forever):
- `cdp-input-keyboard.mjs` step 7: "dispatchTouchEvent
  stays unimplemented (METHOD_NOT_FOUND)" → now asserts it
  SUCCEEDS (M40 arms it). Steps 1–6 untouched.
- `cdp-timer-tick.mjs` step 3: "requestAnimationFrame still
  undefined" → now asserts it EXISTS (M35 implemented rAF;
  the assertion had been false since M35). The timer-tick
  content (steps 1–2) untouched.

**D12 — `Touch` constructor `target: null` is a TypeError**
(missing target), not a null target. The `TouchPoint.target`
field is `Option<NodeRef>` only for the engine-side default;
a JS-constructed `Touch` always has a target.

## §4. Test results (subagent's own runs)

New tests:

- `crates/veyra-js/tests/touch_event.rs` — **7/7**: Touch
  constructor requires identifier+target, defaults+getters,
  TouchEvent defaults+lists (incl. dict-in-list), dispatch
  reaches a listener with the right coords, cancel surfaces
  as prevented, unknown type is a no-op, navigator defaults
  to 0 and exposes nothing else.
- `crates/veyra-engine-api/tests/touch.rs` — **9/9**: tap
  (touchstart+touchend+1 compat click, exact list shapes),
  cancel-start suppresses click, cancel-end suppresses click,
  empty `touchEnd` ends all active (2 fingers → 1 click),
  multi-point start/move/end (move updates coords, no mouse
  while one finger is down), `touchCancel` never clicks,
  unknown-id move/end ignored, emulation toggle 0→1→5→0,
  tap outside buttons reaches no button.
- `crates/veyra-devtools/tests/integration.rs` (+5) —
  **3/3 touch**: tap over raw CDP (driver shape, coords +
  id 0 + 1 compat click), unknown type errors,
  `Emulation.setTouchEmulationEnabled` 0→1→5→0; **2/2
  contexts**: create/list/createTarget-in-context/dispose/
  dispose-again-errors, unknown-context createTarget errors.

Battery (post-M39 baselines: default 768, real-text 788,
no-default 768, paint 40, bidi 28, devtools 90, stub 9;
expected +21: default 789, real-text 809, no-default 789,
devtools 95):

- Default: **789/789, 0 failed** (768 + 21: 7 `touch_event`
  + 9 `touch` + 5 devtools integration).
- Real-text: **809/809, 0 failed** (788 + 21).
- No-default: **789/789, 0 failed** (768 + 21).
- Stub (`cargo test -p veyra-js --no-default-features`): **9/9**.
- Paint 40, bidi 28, devtools 95 (5 unit + 90 integration)
  — all unchanged except the +5.
- Fuzz (release): **2000/2000 iterations, 0 panics**
  (slowest 956 µs, #1710).
- M11 hashes: `m11_style_hashes_unchanged` ok,
  `m11_geometry_hashes_unchanged` ok — identical.
- No flakes in any run; no re-runs needed.

## §5. Gates

- **Gate 1 — `playwright-touch.mjs`: GREEN**
  (`{"ok":true,"ts":5,"te":4,"clicks":3,"last":{"x":100,"y":50,"id":0}}`).
  Steps: (1) `page.touchscreen.tap(100, 50)` on a real
  `hasTouch: true` context → ts=1 te=1 clicks=1 last=(100,50)#0;
  (2) `locator('#btn').tap()` → 2/2/2; (3) disabled tap throws
  "not enabled"; (4) hidden tap throws "not visible";
  (5) `navigator.maxTouchPoints === 1` on the hasTouch page
  + tap works (3/3/3); (6) `touchstart` preventDefault →
  ts/te rise, clicks stay; (7)
  `locator.dispatchEvent('touchstart')` → ts rises (injected
  `TouchEvent` constructor path).
- **Gate 2 — `cdp-touch.mjs`: GREEN** (`{"ok":true}`).
  Steps: (1) emulation enable succeeds, maxTouchPoints 1;
  (2) driver-shape tap → ts=1 te=1 clicks=1, (100,50)#0;
  (3) touchMove updates the point to (110,60);
  (4) unknown type errors; (5) cancelled touchstart → no
  click; (6) touchCancel → touchcancel, no click.
- **Regressions (byte-identical outputs):** `playwright-dom-mo.mjs`
  `{"ok":true,...}`, `playwright-stable.mjs` `{"ok":true,...}`,
  `playwright-click.mjs` `{"ok":true,"count":"5"}`,
  `playwright-keyboard.mjs` `{"ok":true,"value":"!Efan"}`,
  `playwright-network.mjs` `{"ok":true}`; all 16 other
  `cdp-*.mjs` Gate 2 scripts `{"ok":true}` (incl.
  `cdp-input-keyboard.mjs` after the D11 step-7 update and
  `cdp-timer-tick.mjs` after the D11 step-3 update).

## §6. Known gaps & deviations (recorded, not hidden)

- **NO `PointerEvent`**: a tap synthesizes no
  `pointerdown`/`pointerup`. (The driver's tap interceptor
  ignores Veyra's synthetic events anyway — `stop()` returns
  `"done"` on its own — so no gate impact.)
- **NO multi-touch gestures** (pinch/rotate); **NO touch
  scrolling** (Veyra has no scrolling); `touch-action` CSS
  is not modeled.
- **NO browser-context isolation** (D1): contexts share the
  engine — cookies, storage, and the tab pool are common.
  `browser.newContext()` options other than `hasTouch` are
  not applied (viewport, userAgent, locale, etc. are ignored
  by the context creation; the page init still runs the
  armed subset).
- `Touch`/`TouchEvent` lists are plain Arrays (D7); `Touch`
  objects are fresh per read (no identity).
- `composed` unobservable (D8); dict-in-list conversion is
  looser than Chrome (D6).
- `document.createTouch` / `createTouchList` (deprecated)
  absent; `ontouchstart` handler properties absent (Veyra
  has no `on*` properties generally).
- BiDi has no touch (`browsingContext` has no touch
  methods; the BiDi server is untouched by M40).
- `touchMove` for an unknown id is ignored silently; a
  `touchStart` on an already-active id replaces it (D4).

## §7. Parent verification

**Battery (mine, sequential, logs in `~/workspace/m40-logs/
v-*.txt`):** default **789/789, exit 0, 0 warnings**
(768 + 21: 7 `touch_event` + 9 `touch` + 5 devtools
integration); real-text **809/809, exit 0** (2 warning
lines = the pre-existing `veyra-paint` raster.rs:241
`unused_mut` + summary, same as M39); no-default
**789/789, exit 0**; stub (`cargo test -p veyra-js
--no-default-features`) **9/9**; devtools **5 unit + 90
integration = 95**; `touch_event` **7/7**, `touch` **9/9**
(run separately by me); fuzz release **2000/2000, 0
panics** (slowest 972 µs #1710, mine); M11 hashes both
ok; zero flakes in any run.

**Gate 1 (mine): GREEN, exit 0, byte-identical to the
agent** — `{"ok":true,"ts":5,"te":4,"clicks":3,"last":
{"x":100,"y":50,"id":0}}`. **Gate 2 (mine): GREEN, exit
0, `{"ok":true}`.** **Regressions (mine):** dom-mo +
stable + click (`count:"5"`) + keyboard (`value:
"!Efan"`) + network — all GREEN, exit 0, byte-identical
(stable timestamps differ as always — they are
timings). **D11 scripts (mine):** `cdp-input-keyboard.
mjs` and `cdp-timer-tick.mjs` both `{"ok":true}` with
the updated assertions; I read both diffs — exactly
the two steps the agent claims, nothing else.

**Code reads (mine):** `Engine::dispatch_touch_event`
(lib.rs:1224) — group-by-target, `touches` = remaining
active (ending touches removed BEFORE dispatch, spec
correct), `ending` sorted by id, compat mouse only on
`touchEnd` when the active set empties and the first
ending touch had start AND end uncancelled, `touchCancel`
never triggers it; `BoaRuntime::dispatch_touch_event`
(runtime.rs:2035) — single M28 walk, returns the cancel
state; `Touch` constructor (bindings.rs:4550) — `identifier`
+ `target` required, TypeError otherwise; `navigator`
(bindings.rs:4731) — exactly one accessor,
`maxTouchPoints`; `Input.dispatchTouchEvent` arm
(server.rs:2214) — unknown type errors, `id` defaults
to the point index, empty `touchEnd` legal;
`Target.createBrowserContext` / `disposeBrowserContext` /
`getBrowserContexts` arms (server.rs:1224–1300) —
honest errors for unknown/default contexts, ids minted
`ctx-N`.

**CORRECTION to eval §2 (mine):** `locator.tap()` does
NOT funnel through `Touchscreen.apiTap`. The `Touchscreen`
class has two methods: `apiTap` (public
`page.touchscreen.tap`, gated on
`browserContext._options.hasTouch`) and the internal
`tap` (called by `_retryPointerAction`, ungated). The
`locator.tap` hasTouch check is a SEPARATE driver-side
check — `locator.tap` on a non-hasTouch page throws
`"The page does not support tap. Use hasTouch context
option to enable touch support."` (proven by my probe
below, which failed exactly there). The conclusion in §2
stands — both public tap paths need a hasTouch context,
and no CDP-session workaround can substitute — but the
mechanism sentence is wrong.

**D1 re-verified (mine):** `Touchscreen.apiTap` gates on
`browserContext._options.hasTouch` (coreBundle.js:23045);
`browser.newContext` in the CR path sends
`Target.createBrowserContext { disposeOnDetach: true }`
(awaited). My context probe (temp script, deleted after):
`browser.contexts()` 1 → 2 after `newContext({ hasTouch:
true })`; default page `maxTouchPoints === 0`, hasTouch
page `=== 1`; `page.touchscreen.tap` on the default page
throws `"hasTouch must be enabled on the browser context
before using the touchscreen."`; tap on the hasTouch
page → ts=1 te=1 clicks=1. The expansion was forced,
not optional.

**NEW FINDING — cross-tab JS state is NOT isolated
(pre-existing M21 architecture, first exposed by M40).**
My marker probe (temp scripts, deleted after): with a
default page AND a hasTouch page loaded, `window.
__marker = 'hasTouch-page'` set on the hasTouch page is
visible on the default page, and vice versa — the two
Playwright pages share one JS global object. Root cause
(read by me): `Engine` holds ONE `js_runtime`
(engine-api lib.rs:175); `setup_js()` (which mints a
fresh `BoaRuntime`) runs ONLY on navigation (:1672,
:1798); `switch_to_tab` (veyra-core browser.rs:192)
flips only the `active` index. So `evaluate_on_tab` /
`call_function_on_tab` / `serialize_object_tab` and the
input dispatches switch the DOM tab but evaluate and
dispatch in the LAST-NAVIGATED tab's runtime. My raw-CDP
probe on the default target (`/devtools/page/1`,
dispatch replies `{}` success) produced ZERO events on
either page: the dispatch hit-tests the default tab's
DOM but dispatches into the hasTouch tab's runtime,
where the default button's listeners do not exist — a
silent no-op. Consequences: (1) any multi-tab Playwright
script that evaluates or dispatches on tab A after
navigating tab B reads/acts on B's JS state; (2) the
M40 "context" is real at the target/routing level (two
tabs, listed, tagged, each navigates its own document)
but JS isolation is absent — on top of the already
documented no-cookie/storage isolation. The fix is
per-tab runtimes — a real architectural milestone, NOT
a M40 drive-by. Gate 1 is unaffected (single page in
the hasTouch context; the default tab is never
evaluated/dispatched after the hasTouch page is used).
This is the honest next gap, ahead of `createUserContext`
(which would inherit the same hole).

**My own probe mistakes (not Veyra bugs):** first probe
run failed on module resolution (script in /tmp, not in
the client dir) and then on a port regex (`/port (\d+)/`
vs the server's `listening on 127.0.0.1:PORT` line).
Two stray `veyra devtools` servers from the failed probe
runs were killed by exact PID; final check clean.

**DONE decision:** M40 is DONE for its named capability
— touch works end to end through the real driver, Gate 1
+ Gate 2 green, regressions green, battery exact. The
cross-tab JS finding is recorded above as the next gap,
not hidden inside a green gate.

## §9. Files changed

- `crates/veyra-js/src/runtime.rs` — `TouchPoint`,
  `TouchEventInit`, `HostState.max_touch_points`,
  `BoaRuntime::set_max_touch_points`,
  `BoaRuntime::dispatch_touch_event` (real + stub).
- `crates/veyra-js/src/bindings.rs` — `EventState` touch
  lists + modifier flags, `TouchData` / `wrap_touch` /
  `value_to_touch` / `init_touch_list` /
  `parse_touch_event_init`, `build_touch_proto` /
  `build_touch_constructor` / `build_touch_event_proto` /
  `build_touch_event_constructor` / `build_navigator`,
  `install_globals` wiring + doc comment.
- `crates/veyra-js/src/lib.rs` — export `TouchEventInit`,
  `TouchPoint`.
- `crates/veyra-js/tests/touch_event.rs` — NEW (7 tests).
- `crates/veyra-engine-api/src/lib.rs` — `TouchEventKind`,
  `TouchPointInput`, `ActiveTouch`, `Engine::dispatch_touch_event`,
  `Engine::set_touch_emulation`, `setup_js` install +
  clear, engine fields.
- `crates/veyra-engine-api/tests/touch.rs` — NEW (9 tests).
- `crates/veyra-core/src/tab.rs` — `Tab::browser_context_id`,
  `Tab::new_in_context`.
- `crates/veyra-core/src/browser.rs` — `Browser::new_tab_in_context`.
- `crates/veyra-devtools/src/protocol.rs` —
  `TargetInfo::page_in_context`.
- `crates/veyra-devtools/src/actor.rs` —
  `EngineCommand::DispatchTouchEvent` / `SetTouchEmulation`,
  `EngineCommand::CreateTarget.browser_context_id`,
  actor methods + arms, `target_info_for` / `ListTargets`
  context tagging.
- `crates/veyra-devtools/src/server.rs` —
  `Input.dispatchTouchEvent` arm,
  `Emulation.setTouchEmulationEnabled` flip,
  `Target.createBrowserContext` /
  `Target.disposeBrowserContext` arms,
  `Target.getBrowserContexts` listing,
  `Target.createTarget` context validation, `ServerState`
  context store, stale "exactly one context" comments fixed.
- `crates/veyra-bidi/src/dispatch.rs` — `create_target`
  call-site signature update (no behaviour change).
- `crates/veyra-devtools/tests/integration.rs` — +5 tests
  (3 touch, 2 browser-context).
- `crates/veyra-devtools/tests/client/cdp-touch.mjs` — NEW (Gate 2).
- `crates/veyra-devtools/tests/client/playwright-touch.mjs` — NEW (Gate 1).
- `crates/veyra-devtools/tests/client/cdp-input-keyboard.mjs` —
  step 7 updated (D11).
- `crates/veyra-devtools/tests/client/cdp-timer-tick.mjs` —
  step 3 updated (D11).
- `docs/TOUCH_EVALUATION.md` — NEW (this file).
- `docs/DEVTOOLS_EVALUATION.md` §3.20, `docs/ENGINE_DECISIONS.md` §49,
  `docs/ARCHITECTURE.md` §3.44, `docs/ROADMAP.md`,
  `docs/COMPATIBILITY.md` — updated (see below).
