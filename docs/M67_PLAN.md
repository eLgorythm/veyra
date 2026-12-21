# M67 — `input.performActions` / `input.releaseActions` over BiDi

## 1. Goal

Make Puppeteer's real input path work over BiDi: `page.click()`,
`page.hover()`, `page.mouse.*`, `page.keyboard.press/down/up/type`,
`page.touchscreen.tap()` — all of which go through
`input.performActions` today and hit `unknown method` in Veyra.
M66 proved form submission end-to-end but its Gate 2 was
evaluate-driven (`el.click()` via JS) precisely because BiDi had no
input commands; M67 closes that gap so the M66 flows (click-submit,
Enter-submit) are drivable the way a real Puppeteer script drives
them.

Non-goals: `input.setFiles` (spec §7.9.3.3 — needs file inputs and
element refs; its own milestone), real scrolling / wheel (Veyra has
no scroll model), `Element.scrollIntoView` JS binding (does not
exist; below-fold clicking stays out of reach), pointer/keyboard
events beyond what the engine already dispatches (no `PointerEvent`,
no `mouseover`/`mouseenter` family — the M37 deviation stands),
CDP input changes (the CDP path is the reference implementation,
not the patient).

Headline to prove: **`page.click()` and `page.type()` GREEN over
BiDi** — click a button, type into an input, press Enter to submit
a form, tap via touchscreen, double-click fires `dblclick`.

## 2. Audit findings (verified from source, not assumed)

### 2.1 The spec (W3C WD 2026-06-22, §7.9.3.1–2 — read live)

- `input.performActions {context, actions: [SourceActions]}` →
  `{}` (EmptyResult). Remote-end steps: get the input state
  (session + top-level traversable) → extract the action sequence
  (actions by tick) → dispatch actions.
- Source types: `none` (pause only), `key` (pause / `keyDown` /
  `keyUp`, each `{type, value: text}`), `pointer` (optional
  `parameters: {pointerType: "mouse" | "pen" | "touch", default
  "mouse"}`, actions pause / `pointerDown {button, +common}` /
  `pointerUp {button}` / `pointerMove {x, y: float, ?duration,
  ?origin, +common}`), `wheel` (pause / `scroll {x, y, deltaX,
  deltaY: js-int, ?duration, ?origin default "viewport"}`).
- Common pointer properties: `width` / `height` (js-uint),
  `pressure` (0..1), `tangentialPressure`, `twist`,
  `altitudeAngle`, `azimuthAngle`.
- `origin`: `"viewport"` | `"pointer"` | ElementOrigin.
- `input.releaseActions {context}` → `{}`. It resets the
  session's input state for the top-level traversable (undo
  actions in reverse order, then reset).
- `input.setFiles` exists (§7.9.3.3) — out of scope here.

### 2.2 The driver (Puppeteer-core 25.16.0 — read from `crates/veyra-bidi/tests/client/node_modules/puppeteer-core/lib/puppeteer/`)

- `bidi/core/BrowsingContext.js:395` `performActions(actions)`
  sends `input.performActions {context: this.id, actions}`;
  `:401` `releaseActions()` sends `input.releaseActions
  {context}`. `mouse.reset()` calls `releaseActions`.
- `bidi/Input.js:27` `getBidiKeyValue(key)`: special keys map to
  WebDriver private-use code points — Cancel `\uE001`,
  Backspace `\uE003`, Tab `\uE004`, Enter `\uE007`, Shift
  `\uE008`, Control `\uE009`, Alt `\uE00A`, Escape `\uE00C`,
  PageUp/Down `\uE00E`/`\uE00F`, End `\uE010`, Home `\uE011`,
  Arrows `\uE012`–`\uE015`, Insert `\uE016`, Delete `\uE017`,
  Numpad `\uE019`–`\uE028`, F-keys, Meta — everything else
  passes through literally (`"a"`, `"A"`, `"1"`). The full table
  is lines 27–~240; the builder reads it, it is not reproduced
  here. There is NO `code` field on a key action — the server
  must derive `key` / `code` / `text` / `vk_code` / `location`
  from the `value` alone.
- `bidi/Input.js:259` `BidiKeyboard.down/up/press/type`:
  `__puppeteer_keyboard` source, `keyDown`/`keyUp` pairs,
  optional `pause` for `delay`. `sendCharacter` does NOT use
  performActions (evaluate + `execCommand('insertText')`).
- `bidi/Input.js:362` `getBidiButton`: Left 0, Middle 1, Right
  2, Back 3, Forward 4. `BidiMouse.move` (`:394`): one or more
  `pointerMove` with **float** x/y when `steps > 0`
  (`from + (to - from) * (i / steps)`) — the spec says js-int
  but the driver sends floats; the server MUST accept and round,
  not reject. `down`/`up` (`:425`/`:437`): `pointerDown`/
  `pointerUp` with `button`. `click` (`:449`): `pointerMove` +
  (`pointerDown`+`pointerUp`)×(count−1) + `pointerDown` +
  optional `pause` (delay) + `pointerUp`. `wheel` (`:477`):
  wheel source `__puppeteer_wheel`, `scroll {x, y:
  lastMovePoint, deltaX, deltaY}`. `drag*` throw
  `UnsupportedOperation` client-side — they never reach the
  server.
- `bidi/Input.js` `BidiTouchHandle` (`__puppeteer_finger_<id>`,
  `parameters: {pointerType: "touch"}`): start = `pointerMove`
  + `pointerDown` button 0 with properties spread (`width: 1.0,
  height: 1.0, pressure: 0.5` from `BidiTouchscreen.touchStart`);
  move = `pointerMove`; end = `pointerUp` button 0.
- `page.click` flow (`api/ElementHandle.js:690` `clickablePoint`
  → `:1010` `#clickableBox` = evaluate `getClientRects()` —
  works, M58 — plus `:1320` `scrollIntoViewIfNeeded` =
  evaluate `isIntersectingViewport`, early-return when fully
  visible; `scrollIntoView()` is evaluate
  `el.scrollIntoView()`): **Veyra has NO `Element.scrollIntoView`
  JS binding and NO scrolling** (`dom_scroll_into_view` in
  `crates/veyra-engine-api/src/dom.rs:627` is an honest no-op),
  so below-fold elements cannot be clicked via `page.click`.
  Gate 1 keeps every clicked element fully inside the viewport;
  real scrolling is a named follow-up, not M67.

### 2.3 The engine (verified by reading)

- **No `input.` arm exists** in `crates/veyra-bidi/src/`
  (`dispatch.rs`, `protocol.rs`, `server.rs` — zero matches for
  `input.` / `performActions`). That is the whole gap.
- The shared `EngineActor` (`crates/veyra-devtools/src/
  actor.rs`) already has `EngineCommand::DispatchMouseEvent`
  (`:576`), `::DispatchTouchEvent` (`:592`),
  `::DispatchKeyEvent` (`:614`), and the M66 navigation-burst
  snapshot lives in the command loop (`:2065` mouse, `:2102`
  touch, `:2144` key — loader + URL before, burst after). A BiDi
  dispatch that sends the SAME commands gets the burst for free:
  both servers share the actor and the broadcast goes to both.
  No actor change is expected.
- `Engine::dispatch_mouse_event` (`crates/veyra-engine-api/src/
  lib.rs:2112`, kinds at `:584`): hit-tests; `Moved` →
  `mousemove`, `Pressed` → `mousedown`, `Released` → `mouseup`
  + `click` + `dblclick` (when `click_count >= 2`); `detail` =
  click_count. It takes `button`, `buttons` (bitmask), and
  `click_count` from the caller — **the engine tracks NO button
  state and NO click count; the BiDi server must**.
- `Engine::dispatch_touch_event` (`lib.rs:2234`, kinds at
  `:600`): tracks `ActiveTouch` by point id itself; `End` with
  an empty list ends ALL active; the last lift uncancelled runs
  the compatibility mouse sequence (`mousemove` → `mousedown` →
  `mouseup` → `click` via the M37 path). Points are
  `TouchPointInput {id, x, y, radius_x, radius_y,
  rotation_angle, force}` (CDP defaults: id = index, radius 1,
  rotation 0, force 1).
- `Engine::dispatch_key_event` (`lib.rs:2471`) routes to
  `BoaRuntime::dispatch_key_event` (`crates/veyra-js/src/
  runtime.rs:2600`, `KeyEventKind` at `:548`): it keys off the
  `key` NAME — Enter → `keypress` charCode 13 + the M66
  implicit-submit rule; Backspace/Delete → delete;
  Arrows/Home/End → caret move (`move_caret`, honors shift);
  printable iff `text` is non-empty → `keypress` + `beforeinput`
  + insert + `input`; Shift/Control/Alt/Meta → keydown only;
  Tab/Escape/F-keys → keydown only. `code` surfaces ONLY as
  `event.code`. `modifiers` are CDP bits (alt 1, ctrl 2, meta 4,
  shift 8). `text` is the insertion text (CDP supplies it; BiDi
  must derive it: the printable char on KeyDown, `""` otherwise
  and on KeyUp).
- `runtime.rs:2288` `dispatch_mouse_event` dispatches one event
  type and runs the M66 click default action for `click`
  (`form::click_default_action`) — so a BiDi pointerUp that
  reaches `Released` submits/forms exactly like a CDP click.
- Session state: `crates/veyra-bidi/src/session.rs` — `Session`
  holds per-session maps (`intercepts`, `held`, `pending`,
  `request_methods`); `SessionStore` is a `Mutex<HashMap<String,
  Session>>`. The input state is a new field there, following
  the `request_methods` pattern. Dispatch helpers exist:
  `parse_context` (`dispatch.rs:481`), error codes in
  `protocol.rs:33-47` (`INVALID_ARGUMENT`,
  `NO_SUCH_BROWSING_CONTEXT`, `UNSUPPORTED_OPERATION`, ...).
  `dispatch()` (`dispatch.rs:~70`) matches on the method string;
  the new arms slot in beside `network.setCacheBehavior`.

## 3. Design (Tier 1)

New module `crates/veyra-bidi/src/input.rs` + two arms in
`dispatch.rs` (`"input.performActions"`,
`"input.releaseActions"`). BiDi method count 36 → **38**.

### 3.1 Input state — per (session, context)

`Session` gains `input_states: HashMap<u64, InputState>`
(keyed by target id — the spec's "session + top-level
traversable"). Per state, per source id:

- Pointer: `x, y` (last position, f64 — floats arrive),
  `buttons: u32` (CDP bitmask: left 1, right 2, middle 4),
  `pointer_type` (`"mouse"` / `"pen"` / `"touch"`),
  last-`pointerDown` record `(button, x, y, Instant)` for
  `click_count`, and for touch the stable engine point id.
- Key: `held: HashSet<String>` of modifier key names
  (`"Shift"`, `"Control"`, `"Alt"`, `"Meta"`) → the `modifiers`
  bitmask for every key event.

State survives navigation (same target id) and dies with the
session (the struct is dropped — no actor change, no cleanup
on navigation). `releaseActions` clears it after dispatching
the undo (see §3.4).

### 3.2 Tick execution

Validate the whole call first (extract phase), then dispatch.
Ticks run `0..max_len` across sources in call order; a source
whose list is exhausted pauses that tick. `pause {duration}`
sleeps (`tokio::time::sleep`); a `pointerMove` with `duration`
sleeps then dispatches at the final position (no interpolation
— documented). The dispatch is synchronous through the actor
(the same awaited path as `navigate`); the pump needs no
change (performActions is a normal command, not a decision —
the M60 pump lesson does not apply). The navigation burst for
a click-submit / link-click arrives via the actor broadcast
after the response, exactly as for `navigate`.

### 3.3 Pointer mapping

- `pointerMove`: origin `"viewport"` (default when absent) =
  absolute CSS coords; origin `"pointer"` = relative to the
  source's last position (state must exist — a first action
  with origin `"pointer"` and no prior position is `invalid
  argument`); element origin → `unsupported operation`
  (Tier 2: resolve via the M53 shared refs). Floats are
  rounded to the engine's f64 coords (the engine takes f64 —
  no rounding loss; the point is only that floats must not be
  rejected). A move dispatches `Moved` at the new position and
  updates the state. For a touch source, a move before any
  down only updates the state (the engine creates the touch at
  the down position); a move while down dispatches engine
  `Move` for that point id.
- `pointerDown {button}`: buttons 0–4 only (5+ → `invalid
  argument`); bit set for 0/1/2 (left 1, middle 4, right 2);
  buttons 3/4 (back/forward) dispatch with their button value
  and the bitmask unchanged (no CDP bit exists for them).
  `click_count`: same button + same rounded position + within
  500 ms of the previous down on this source → count + 1, else
  1. Dispatch engine `Pressed` at the last position.
  For a touch source: dispatch engine `Start` at the last
  position with `radius_x = width` (default 1), `radius_y =
  height` (default 1), `force = pressure` (default 1),
  `rotation_angle = 0` (no twist mapping — documented).
- `pointerUp {button}`: clear the bit (0/1/2); dispatch
  engine `Released` at the last position (mouseup → click →
  dblclick when count ≥ 2). For a touch source: dispatch
  engine `End` for that point id (NOT the empty-list form —
  other fingers must survive).
- `pointerType "pen"`: treated as mouse (documented — Veyra
  has no `PointerEvent`, so no engine distinction exists).
- A `pointerDown`/`pointerUp` with no prior `pointerMove` in
  the state dispatches at `(0, 0)` (the Puppeteer default —
  `BidiMouse` starts at `{x: 0, y: 0}`; the state is born there,
  not an error).

### 3.4 Key mapping

A table in `input.rs`, built from Puppeteer's
`getBidiKeyValue` (Input.js:27–~240) plus a US-layout `code`
derivation:

- PUA `\uE0xx` → `(key, code, vk_code, location)`: Enter
  `\uE007` → `("Enter", "Enter", 13, 0)`, Backspace `\uE003` →
  `("Backspace", "Backspace", 8, 0)`, Tab `\uE004` →
  `("Tab", "Tab", 9, 0)`, Escape `\uE00C` → `("Escape",
  "Escape", 27, 0)`, Arrows `\uE012`–`\uE015` →
  `("ArrowLeft"…, "ArrowLeft"…, 37–40, 0)`, Delete `\uE017` →
  `("Delete", "Delete", 46, 0)`, Home/End/PageUp/PageDown,
  Insert, F1–F12 (vk 112–123), Numpad (location 3, vk
  96–105 / 106 / 107 / 109 / 110 / 111), Shift `\uE008` →
  `("Shift", "ShiftLeft", 16, 1)`, Control `\uE009` →
  `("Control", "ControlLeft", 17, 1)`, Alt `\uE00A` →
  `("Alt", "AltLeft", 18, 1)`, Meta → `("Meta", "MetaLeft",
  91, 1)`. Unknown PUA (no row in the table) → `invalid
  argument` — never guess a key name.
- Printable single char (not PUA): `key` = the char, `text` =
  the char on KeyDown ("" on KeyUp), `code` = US-layout
  derivation (`a`–`z` → `KeyX`, `0`–`9` → `DigitX`, common
  punctuation → their codes, else `""`), `vk_code` = the
  uppercased ASCII code for letters / digit value for digits /
  the char's code point otherwise, `location` 0.
- `keyDown`: held-modifier set updates first for modifier
  keys, then dispatch `KeyDown` with `modifiers` from the held
  set. `keyUp`: dispatch `KeyUp` (`text` always `""`), then
  remove a modifier from the held set. A `keyUp` for a key
  never pressed is NOT an error (Chrome tolerates it; the
  dispatch is a no-op for state, the event still dispatches).
- `value` missing / not a string / empty string → `invalid
  argument`.

### 3.5 Wheel, `none`, release

- Wheel source, well-formed → `unsupported operation`,
  returned BEFORE dispatching anything (no partial effects —
  the extract phase sees the wheel source and refuses the
  whole call). Veyra has no scrolling and no wheel-event
  dispatch; a fake success would be worse. Puppeteer's
  `mouse.wheel()` then throws — documented, honest.
- `none` source: only `pause` actions (anything else →
  `invalid argument`); sleeps the duration.
- `releaseActions {context}`: build the undo from the state —
  keys still held, in reverse down order → `KeyUp` each;
  pointer buttons still down → `pointerUp` each at the last
  position (touch: engine `End` for the point); then drop the
  state and return `{}`. Unknown context → `no such browsing
  context` (same check as every other context command).

### 3.6 Validation order (extract phase — all before any dispatch)

Missing `context` / unparseable / unknown target → `no such
browsing context` (via `parse_context` + `actor.get_target`,
the navigate pattern). Missing `actions` / not an array →
`invalid argument`. Unknown source `type`, duplicate source
`id` in one call, unknown action `type` for the source,
`pointerMove` without x/y, `pointerDown`/`pointerUp` button
not a js-uint or > 4, `keyDown`/`keyUp` without a string
`value`, wheel source, element origin → the errors above
(`invalid argument`, except wheel / element-origin which are
`unsupported operation`). Malformed beats unsupported: a
wheel source with a missing `deltaX` is `invalid argument`,
not `unsupported operation`.

## 4. Tier 1 scope (what ships)

- `input.performActions` + `input.releaseActions`, key +
  pointer (mouse / pen-as-mouse / touch) + none sources, tick
  execution, pause sleeps, per-(session, context) state,
  click-count tracking, modifier tracking, US-layout code
  derivation, wheel → `unsupported operation`, element origin
  → `unsupported operation`.
- Gate 1 is a REAL Puppeteer gate (not evaluate-driven):
  `page.click`, `page.hover`, `page.mouse.move/down/up/click`,
  `page.keyboard.press/down/up/type`, `page.touchscreen.tap`
  and multi-touch handles.
- Gate 2 (raw BiDi) pins the wire: result shapes, every
  validation error, tick order, pause timing, click_count /
  dblclick, `pointer` origin, release undo, wheel + element
  origin refusals.

## 5. Deviations & known limits (accepted up front)

(a) Right-button release fires `click` (the engine's
`Released` always dispatches mouseup → click). Same as the
CDP path since M37 — Chrome does not fire `click` for a
right-button release. Gate 1 asserts mousedown/mouseup/button
only for the right button, never `click`.
(b) `pointerDown` then `pointerUp` on DIFFERENT targets fires
`click` on the up target (engine hit-tests the up position;
the down target is not remembered). Same as the CDP path.
(c) No `PointerEvent`, no `mouseover`/`mouseenter`/`mouseout`/
`mouseleave`, no `contextmenu` — the M37 scope stands.
(d) `code` for punctuation outside the US-layout table is `""`
(the char still inserts; only `event.code` is affected).
(e) `pointerMove` `duration` sleeps then jumps (no
interpolation). `pause` without `duration` sleeps 0.
(f) Wheel is refused, not faked. Element origin is refused,
not faked.
(g) Below-fold clicking via `page.click` cannot work (no
`scrollIntoView` binding, no scrolling) — Gate 1 keeps
everything fully in-viewport; the `scrollIntoViewIfNeeded`
early-return path is what the gate relies on.
(h) `click_count` timing window is 500 ms, server-side (Chrome
uses the OS double-click interval; Veyra has no OS setting to
read — the constant is documented in code).

## 6. Gates

### Gate 0 — unit tests (new `input.rs` + bidi lib)

- PUA table: every row Puppeteer sends (Enter, Backspace, Tab,
  Escape, arrows, Delete, Home/End, F1, Shift/Control/Alt)
  maps to the right `(key, code, vk_code)`; unknown PUA →
  error.
- Printable derivation: `"a"` → `("a", "KeyA", 65)`, `"A"` →
  `("A", "KeyA", 65)`, `"1"` → `("1", "Digit1", 49)`.
- Click-count: same button+position within the window → 2,
  different button → 1, different position → 1.
- Tick extraction: two sources, uneven lengths → the shorter
  pauses after exhaustion; duplicate source id → error;
  wheel source → `unsupported operation` before dispatch.
- Release: held Shift + held button → undo dispatches keyUp +
  pointerUp, state dropped.

### Gate 1 — Puppeteer (`crates/veyra-bidi/tests/client/puppeteer-input-bidi.mjs`, ALL STEPS OK)

Node fixture server in the script (the M66 pattern), page
`/page-input.html` (all targets fully in-viewport): a button
with a click counter + a `dblclick` counter + a mousedown /
mouseup / button log; a link to `/page-input-2.html`
(navigation via click — proves the burst over BiDi:
`page.url()` updates, `waitForNavigation` resolves); a text
input + textarea; a checkbox + radio group; a form with a text
input + submit button (re-proves M66 over BiDi input:
`page.click` on submit, and `keyboard.press("Enter")` in the
input); a `keydown` listener recording `(key, code, shiftKey)`
into `window.__keys`.

Steps: (1) `page.click` on the button → counters 1/0, log
`mousedown,mouseup,button=0,buttons=1`; (2) `page.click`
`{count: 2}` → click 2, `dblclick` 1, second click `detail`
2; (3) right-click → mousedown/mouseup button 2, NO `click`
assertion (deviation (a)); (4) `page.hover` → `mousemove`
recorded, no click; (5) `page.mouse.move` with `steps: 5` →
  several `mousemove`s (floats accepted); (6) `page.type`
  into the input → value exact; (7) `keyboard.press("Enter")`
  in the input → form submits (M66 rule, now via BiDi);
  (8) `keyboard.press("Backspace")` ×2 → value shrinks;
  (9) `keyboard.down("Shift")` + `press("ArrowLeft")` →
  selection extends (assert `selectionStart < selectionEnd`
  via evaluate); `keyboard.up("Shift")`; (10) `keydown`
  listener: `press("a")` → `key "a", code "KeyA", shiftKey
  false`; `down("Shift")` + `press("a")` → `key "A"`,
  `shiftKey true`; `releaseActions` (via `mouse.reset()`) →
  `press("a")` → `shiftKey false` again; (11) checkbox/radio
  via `page.click` → checked flips, group unchecks (M66
  state, now driven by real clicks); (12) link click →
  navigation, `page.url()` is the new page;
  (13) `page.touchscreen.tap` on the button → `touchstart` +
  `touchend` + click counter +1 (compatibility sequence);
  (14) two-finger `touchStart` handles → two `touchstart`
  events, both `touchend` on `end()`; (15) `mouse.wheel` →
  throws (unsupported, honest).

### Gate 2 — raw BiDi (`crates/veyra-bidi/tests/client/raw-input-bidi.mjs`, ALL STEPS OK)

Field-for-field over a raw WebSocket: `performActions`
result `{}`; `releaseActions` result `{}`; validation errors
(missing `context`, unknown context → `no such browsing
context`, missing `actions`, unknown source type, unknown
action type, duplicate source id, `pointerDown` button 5,
`pointerMove` without `x`, `keyDown` without `value`,
unknown PUA `\uE0FF` → `invalid argument`); wheel →
`unsupported operation`; element origin (`{element: …}`) →
`unsupported operation`; two sources in one call both
dispatch (key + pointer, tick order); `pause` duration honored
(elapsed ≥ duration); click_count: two rapid downs on the same
spot → second `click` has `detail` 2 and `dblclick` fires;
`pointer` origin move is relative; release undo (hold Shift
via `keyDown`, `releaseActions`, then `keyDown "a"` →
`shiftKey false`); unknown method still `unknown method`
(`input.setFiles` stays unimplemented — assert the error,
not the feature).

### Gate 3 — no regressions

CDP input scripts (M37 mouse / M38 keyboard / M40 touch) +
the M59–M66 BiDi scripts, unmodified, all green. The CDP
paths share the engine functions — any change to
`dispatch_mouse_event` / `dispatch_key_event` signatures
would break them first.

## 7. Regression & battery baselines (M66 parent-verified)

Regression suite is 76 scripts (69 runner + 7 raw). M67 adds
Gate 1 to the runner and Gate 2 to the raw set → **70 runner
+ 8 raw = 78**. Wikipedia (`playwright-wikipedia.mjs`) is a
known environmental flake (10 s debug timeout on slow-network
days; the 30 s release copy proves it) — never weaken the
gate for it.

Battery baselines (M66 parent run 2026-11-11): default
**1151**, real-text **1171**, no-default **1151**, stub **45**,
paint **38**, bidi **78**, devtools **106**, M11 hashes
unchanged, fuzz **2000/2000**, true-no-default **70/47**
(failure set identical to M65). Expect default / real-text /
no-default to rise by exactly the number of new `input.rs`
unit tests; everything else must match exactly. Run suites
SEQUENTIALLY on an idle VM (the M66 contention lesson);
`cargo build --offline` (debug + release) before gates —
the binary build is part of the gate precondition (M59
lesson).

## 8. Files to touch

- NEW `crates/veyra-bidi/src/input.rs`: `InputState`,
  PUA table, US-layout code derivation, tick extraction,
  validation, dispatch mapping to `EngineCommand`s.
- `crates/veyra-bidi/src/session.rs`: `Session.input_states`.
- `crates/veyra-bidi/src/dispatch.rs`: two arms (+ imports);
  BiDi method count 36 → 38 (update COMPATIBILITY.md).
- `crates/veyra-bidi/src/lib.rs` (or `main.rs`): module
  declaration, if the crate lists modules explicitly.
- NEW `crates/veyra-bidi/tests/client/puppeteer-input-bidi.mjs`
  (Gate 1) + `raw-input-bidi.mjs` (Gate 2).
- `docs/NETWORK_INPUT_BIDI_EVALUATION.md`: §§1–6 (builder) +
  §7 (parent).
- NO engine change expected. NO CDP change. NO protocol.rs
  change (the error codes exist). NO pump change.

## 9. Risks

- The `code` derivation is a US-layout guess for punctuation
  outside the table — observable only via `event.code`
  (deviation (d)); the gate pins the common keys, not the
  whole table.
- `page.click` on a real-world page may scroll first — Veyra
  cannot scroll, so the gate fixture is deliberately small
  and fully in-viewport (deviation (g)). This is a fixture
  constraint, not a code gap.
- Tick interleaving with two sources is specified but
  Puppeteer never sends multi-source calls — Gate 2 pins it
  anyway so the raw path is honest.
- The 500 ms click-count window is a constant, not the OS
  setting — documented in code (deviation (h)).
