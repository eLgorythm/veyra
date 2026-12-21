# M67 — `input.performActions` / `input.releaseActions` over BiDi: Evaluation

## §1. What was built

`page.click()` and `page.type()` are green over BiDi for the first
time: Puppeteer's whole input surface (`mouse`, `keyboard`,
`touchscreen`) now drives Veyra through the two new BiDi commands.
There is no CDP input change and no pump change — the commands are
normal (non-decision) commands, and the M66 navigation burst comes
for free because the dispatch goes through the shared `EngineActor`
commands.

Tier 1, as built:

- **New commands.** `input.performActions {context, actions}` →
  `{}` and `input.releaseActions {context}` → `{}` (W3C WD
  2026-06-22 §7.9.3.1–2). BiDi methods 36 → **38**. Arms in
  `crates/veyra-bidi/src/dispatch.rs:170,173`
  (`input_perform_actions` :3748, `input_release_actions` :3773,
  `parse_input_context` :3729 — missing/unparseable context is
  `no such browsing context`, per plan §3.6, not `invalid
  argument`). `lib.rs:17` declares the new module.
- **New `crates/veyra-bidi/src/input.rs` (1,536 lines).** Whole-call
  validation first (`extract_actions` :501 — malformed beats
  unsupported: wheel / element origin are refused only after the
  whole call validates), then tick execution (`tick_count` :752;
  ticks `0..max_len` across sources in call order; exhausted
  sources pause). Per-(session, context) `InputState`
  (`PointerState` :50, `PointerType` :103, `InputState` :113) in
  `Session.input_states` (`session.rs:107`, init :122) — survives
  navigation, dies with the session. Pointer state: position +
  `positioned`, buttons bitmask (left 1, right 2, middle 4),
  last-down record for the click count (`next_click_count` :839:
  same button + same rounded position + within 500 ms → count+1,
  else 1); key state: held modifiers in down order → CDP
  modifiers bitmask. Floats accepted on x/y/width/height/pressure
  (Puppeteer's `steps > 0` moves send floats). `pause` /
  pointerMove `duration` sleep (`tokio::time::sleep`) then jump to
  the final position (no interpolation). `releaseActions` undoes
  from state (held keys reverse order with shrinking modifiers,
  buttons still down → pointerUp each at last position, touch →
  engine `End`) then drops the state.
- **Pointer mapping.** Viewport origin = absolute; `"pointer"`
  origin = relative to the last position (first action with it and
  no prior position → `invalid argument`, decided in a preflight
  that simulates `positioned`-ness in tick order seeded from live
  state, so the error lands BEFORE any dispatch); element origin →
  `unsupported operation` (Tier 2). Buttons 0–4 only (5+ →
  `invalid argument`); bits set for 0/1/2, buttons 3/4 dispatch
  with value and bitmask unchanged; down/up with no prior move
  dispatch at `(0,0)` (Puppeteer's default). Touch down dispatches
  engine `Start` with radius_x=width (default 1), radius_y=height
  (default 1), force=pressure (default 1), rotation 0; pointerUp
  clears the bit and dispatches `Released` (touch: engine `End`
  for that point id, NOT the empty-list form). `"pen"` treated as
  mouse. Move dispatches `Moved` and updates state (touch move
  before down only updates state; while down dispatches engine
  `Move`).
- **Key mapping.** `map_key_value` (:343) over one table
  (`pua_key_name` :167, `mapping_for_name` :230): the full
  Puppeteer PUA table (Cancel `\uE001` … MetaRight `\uE053`),
  single code points pass through, `KeyA`–`KeyZ` → lowercase,
  `Digit0`–`Digit9` → digits, punctuation → US-layout codes
  (`printable_mapping` :307; punctuation outside the table →
  `code: ""`, deviation (d)); Numpad → location 3, else 0;
  vk_code = uppercased ASCII / digit value / char code point.
  Unknown PUA / empty / gibberish `value` → `invalid argument`.
  No `code` field is ever read from the client — the server
  derives key/code/text/vk_code/location from `value` alone.
  keyDown updates held modifiers first for modifier keys; keyUp
  dispatches then removes; keyUp for a never-pressed key is NOT
  an error.
- **Wheel source**, well-formed → `unsupported operation` BEFORE
  dispatching anything (no partial effects). `none` source only
  allows `pause`.
- **Shift application (engine, §5(i)).** `BoaRuntime::dispatch_key_event`
  (`crates/veyra-js/src/runtime.rs:2640`, fix at :2667) now
  uppercases a single lowercase ASCII letter when the shift
  modifier bit is set and `text == key` — the plan's Gate 1 step
  10 premise was false in the current runtime (no shift
  application anywhere; shared with the CDP path, ungated since
  M38). Digits/punctuation shift mapping stays a follow-up.
- **Minimal `IntersectionObserver` (engine, §5(j)).** NEW
  `crates/veyra-js/src/intersection.rs` (668 lines), installed in
  `install_globals` (`bindings.rs:6660`). Honest subset, documented
  in the module header: constructor requires a callable callback;
  non-null `root` → `TypeError` (no scrolling containers);
  `rootMargin`/`threshold` accepted but IGNORED (Tier 2 — the
  initial entry always fires, as in Chrome, so the ratio the
  driver reads is unaffected); `observe(target)` requires an
  Element and delivers the INITIAL entry SYNCHRONOUSLY inside
  `observe()` (Chrome queues it as a task; Veyra has no observer
  task queue — documented deviation); entry numbers are real
  (target border box from the layout hook ∩ live viewport;
  `ratio = inter_area / target_area`, zero-area target → 1 iff
  the point is inside the viewport; no-box target → all zeros,
  ratio 0; `rootBounds` = viewport DOMRect; `time` = same clock as
  `performance.now()`); `unobserve`/`disconnect` remove targets
  (later `observe()` re-delivers); `takeRecords()` returns `[]`
  (nothing is ever queued); a throwing callback is recorded in
  `errors_staging` (the M23 MutationObserver pattern), never
  propagated out of `observe()`.
- **`SVGElement` global (engine, §5(k)).** `bindings.rs:6380` —
  abstract constructor (`Illegal constructor`), prototype chaining
  to `Element.prototype` (the Chrome chain). No SVG element
  constructors are added: Veyra parses no SVG, so there is nothing
  to construct one from.
- **`Element.clientWidth` / `clientHeight` (engine, §5(l)).**
  `bindings.rs:2741` — getters on the Element proto returning the
  layout-hook border-box width/height. No hook → `TypeError` (like
  `getBoundingClientRect`); no box → 0. Deviation: Chrome's
  clientWidth is the PADDING-box width; Veyra returns the
  border-box width — exact for borderless elements (including
  `documentElement`, the case the driver needs) and off by the
  border widths otherwise (Tier 2).
- **`dblclick` fires only at `click_count == 2` (engine, §5(m)).**
  `crates/veyra-engine-api/src/lib.rs:2189` (was `>= 2` since M37):
  a third rapid click is `click` with `detail` 3 and fires NO
  second `dblclick` — Chrome's behaviour. The old rule double-fired
  it, which Gate 1 step 2 exposed.
- **Anchor navigation (engine, §5(n)).** Clicking an `<a href>`
  never navigated in Veyra — not over CDP either; the click default
  action (`form::click_default_action`, `form.rs:651`) knew only
  form controls. New `NavigateAction` (`runtime.rs` — struct after
  `SubmitAction`, `HostState.navigate_actions`, `take_navigate_actions`
  :1191) + drain in `Engine::after_js_for` (`lib.rs:1525`,
  `navigate_with_body(url, "GET", None)`, single take, the M57/M66
  shape). The branch walks up to the nearest enclosing anchor
  (`enclosing_anchor` :744 — the hit-test returns the deepest
  element, so `<a><span>` clicks land on the span), resolves the
  href (`resolve_href` :761, same pattern as `form_action_url`),
  and queues only a plain same-tab GET: `target` other than absent
  / `_self` is a Tier 2 no-op; non-http(s) schemes are a no-op
  (`mailto:`, `javascript:` — never fetched, never faked); a
  resolved URL equal to the document URL is a no-op (fragment-only
  / self-link — no scrolling, no `hashchange`). Also fixed:
  `VeyraUrl::resolve` treated a fragment-only reference as a
  relative path against the base directory (`#top` →
  `http://127.0.0.1/`); it now inherits path + query per RFC 3986
  §5.2.2 (`crates/veyra-core/src/url.rs:78`, +1 unit test).
- **No protocol change beyond the two commands.** No engine change
  to the dispatch functions themselves, no CDP change, no
  `protocol.rs` change, no pump change.

## §2. Audit (what the plan found, confirmed in the code)

The plan's audit held, with three corrections found by the builder
before implementing (see §5(i)–(l)):

- Spec: W3C WD 2026-06-22 §7.9.3.1–2, verified live by the parent.
  `input.performActions {context, actions: [SourceActions]}` →
  `{}`; `input.releaseActions {context}` → `{}`.
  `input.setFiles` (§7.9.3.3) exists — out of scope.
- Driver (Puppeteer-core 25.16.0, read from source):
  `bidi/core/BrowsingContext.js:395` `performActions` sends
  `input.performActions {context: this.id, actions}`; `:401`
  `releaseActions()` sends `input.releaseActions {context}`;
  `mouse.reset()` calls `releaseActions`. `bidi/Input.js:27`
  `getBidiKeyValue` (full PUA table + US-layout derivation, no
  `code` field on key actions); `:362` `getBidiButton` (Left 0,
  Middle 1, Right 2, Back 3, Forward 4); `:394` `BidiMouse.move`
  (float x/y when `steps > 0`); `:425`/`:437` down/up;
  `:449` `click` (move + (down+up)×(count−1) + down + pause + up);
  `:477` `wheel` (`__puppeteer_wheel`, scroll `{x, y, deltaX,
  deltaY}`); `drag*` throw `UnsupportedOperation` client-side.
  `BidiTouchHandle` (`__puppeteer_finger_<id>`,
  `parameters: {pointerType: "touch"}`): start = pointerMove +
  pointerDown button 0 with properties spread (width 1.0, height
  1.0, pressure 0.5); move = pointerMove; end = pointerUp button
  0. **Verified by the builder from `bidi/Input.js`:
  `touchscreen.tap(x, y)` and `touchStart(x, y)` take
  COORDINATES, not selectors** (`api/Input.js:177`,
  `bidi/Input.js:616`). `page.click` flow (`api/ElementHandle.js:690`
  clickablePoint → `:1010` #clickableBox = evaluate
  `getClientRects()` — works, M58 — plus `:1320`
  scrollIntoViewIfNeeded = evaluate `isIntersectingViewport`).
- Engine: NO `input.` arm existed in `crates/veyra-bidi/src/`.
  Shared `EngineActor` already has
  `EngineCommand::DispatchMouseEvent` (`actor.rs:576`),
  `::DispatchTouchEvent` (`:592`), `::DispatchKeyEvent` (`:614`),
  and the M66 navigation-burst snapshot in the command loop
  (`:2065` mouse, `:2102` touch, `:2144` key) — a BiDi dispatch
  sending the SAME commands gets the burst for free; no actor
  change was needed (confirmed: none made). `Engine::dispatch_mouse_event`
  (`lib.rs:2112`) takes `button`, `buttons`, `click_count` from the
  caller — the engine tracks NO button state and NO click count;
  the BiDi server must. `Engine::dispatch_touch_event` (`lib.rs:2234`)
  tracks `ActiveTouch` by point id itself; End with empty list ends
  ALL; last lift uncancelled runs the compatibility mouse sequence.
  `Engine::dispatch_key_event` (`lib.rs:2471`) → `BoaRuntime::dispatch_key_event`
  (`runtime.rs:2640`): keys off the `key` NAME; Enter → keypress
  charCode 13 + M66 implicit-submit rule; Backspace/Delete →
  delete; Arrows/Home/End → caret move (honors shift); printable
  iff `text` non-empty → keypress + beforeinput + insert + input;
  Shift/Control/Alt/Meta → keydown only. `code` surfaces ONLY as
  `event.code`. `modifiers` are CDP bits (alt 1, ctrl 2, meta 4,
  shift 8).
- Session state: `Session` holds per-session maps; `SessionStore`
  is a `Mutex<HashMap<String, Session>>`; access via
  `state.sessions.with_session(id, |s| {...})`. Dispatch helpers:
  `parse_context` (`dispatch.rs:481`), error codes in
  `protocol.rs:33-47`. Actor methods:
  `dispatch_mouse_event(target_id, kind, x, y, button, buttons,
  click_count)` (actor.rs:1299), `dispatch_touch_event(target_id,
  kind, points)` (:1323), `dispatch_key_event(target_id, kind, key,
  code, text, vk_code, location, modifiers)` (:1357).

## §3. Design decisions (as built)

Per plan §3, with the additions in §1:

- `Session.input_states: HashMap<u64, InputState>` — keyed by
  context id, per session. Survives navigation (the input state
  is a session concept, not a document one), dies with the
  session. `releaseActions` drops it after undoing.
- Validation order: missing/unparseable/unknown context → `no such
  browsing context`; missing/not-array `actions` → `invalid
  argument`; unknown source/action type, duplicate source id,
  pointerMove without x/y, button not js-uint or > 4, keyDown/keyUp
  without string value, wheel, element origin → as in plan §3.6;
  malformed beats unsupported.
- Tick execution: validate the whole call first (extract phase),
  ticks `0..max_len` across sources in call order, exhausted
  source pauses. `pause {duration}` sleeps; pointerMove `duration`
  sleeps then dispatches at the final position (no interpolation).
- Pump needs NO change (normal command, not a decision) —
  confirmed: none made.
- The engine's `Released` arm always dispatches mouseup → click
  (deviation (a) stands); the server's click-count rule is the
  only click-count source for BiDi (CDP drivers send their own
  `clickCount`).

## §4. Gates

- Gate 0 (lib): veyra-bidi lib **64/64** (57 + 7 new input tests:
  PUA table rows, unknown PUA → `invalid argument`, printable
  derivation, click-count cases, whole-call validation, wheel +
  element origin → `unsupported operation`, release undo),
  veyra-js lib **125/125** (116 + 9 new: shift application,
  IntersectionObserver ×3 (`initial_entry_ratio_for_in_and_out_of_viewport`
  — the exact Puppeteer `isIntersectingViewport` shape —,
  `observe_twice_delivers_once_and_disconnect_rearms`,
  `constructor_and_target_validation`), `SVGElement` instanceof,
  `clientWidth`/`clientHeight`, anchor navigation ×3 (plain GET,
  edge cases queue nothing, descendant-of-anchor navigates)),
  veyra-core lib **14/14** (13 + 1 fragment-only resolve),
  veyra-engine-api **245/245** (all binaries),
  veyra-net lib **28/28**, veyra-resource **57/57**.
- Gate 1 (`puppeteer-input-bidi.mjs`, Puppeteer over BiDi,
  PRIMARY): **ALL STEPS OK, 33 assertions** (log
  `~/workspace/m67-logs/gate1-puppeteer-input8.log`). Steps 1–15
  per plan: click counter + mousedown/mouseup/button log, count: 2
  → click 3 / dblclick 1 / second click detail 2, right-click
  mousedown/mouseup button 2, hover → mousemove no click,
  mouse.move steps 5 → several mousemoves (floats accepted),
  page.type exact, Enter → form submits (M66 rule, now via BiDi),
  Backspace ×2 shrinks, Shift+ArrowLeft extends the selection,
  keydown listener (Shift+`a` → key `"A"` / code `"KeyA"` /
  shiftKey true; after `mouse.reset()` → shiftKey false),
  checkbox/radio via page.click, link click → navigation to
  `/page-input-2.html` (M66 burst over BiDi), touchscreen tap →
  touchstart + touchend + one click, two-finger touchStart →
  two touchstart / both touchend, mouse.wheel → throws
  (unsupported, honest).
- Gate 2 (`raw-input-bidi.mjs`, raw BiDi): **ALL STEPS OK, 24
  assertions** (A 2, B 10, C 3, D 2, E 1, F 3, G 1, H 1, I 1; log
  `~/workspace/m67-logs/gate2-raw-input4.log`). Phases A–I per
  plan: result `{}` shapes, validation errors, wheel →
  `unsupported operation`, element origin → `unsupported
  operation`, two sources in one call both dispatch, pause
  duration honored, click count (two rapid downs → second click
  detail 2 + dblclick once), `pointer` origin relative,
  release undo, `input.setFiles` stays unimplemented.
- Gate 3: CDP input scripts 6/6 (`cdp-input-mouse`,
  `cdp-input-keyboard`, `cdp-touch`, `playwright-click`,
  `playwright-keyboard`, `playwright-touch`) + M59–M66 BiDi scripts
  15/15, unmodified — **21/21** (log
  `~/workspace/m67-logs/gate3.log`).
- Regressions: **68/70 runner + 8/8 raw, 78/78 effective**
  (M66: 76; +2 new scripts: `puppeteer-input-bidi` through the
  runner, `raw-input-bidi` through raw). Runner failures:
  `playwright-early-dcl.mjs` (known title-read race — passes in
  isolation, log `~/workspace/m67-logs/reg-early-dcl-rerun.log`)
  and `playwright-wikipedia.mjs` (`page.goto: Timeout 10000ms
  exceeded` — proven environmental by the release 30 s copy:
  `{"ok":true,"ms":3552,"title":"Internet - Wikipedia"}`, log
  `~/workspace/m67-logs/wikipedia-30s.log`; copy deleted after,
  diff-verified to change only the four `10_000` → `30_000`
  sites). Raw 8/8 (log `~/workspace/m67-logs/raw-run.log`).
- Battery (driver `~/workspace/m67-logs/run-battery.sh`, interrupted
  once by a runtime restart mid-realtext and resumed with
  `run-battery-resume.sh` — default kept from the first run, all
  later phases re-run in full): default **1166/1** (M66: 1151/0;
  +16 = +7 bidi +9 js exactly; the 1 failure is the known
  `m12_probe_layouts_stay_out_of_phases` probe-counter race,
  confirmed passing in isolation), real-text **1187/0** (1171;
  +16), no-default **1167/0** (1151; +16), stub **45/0**, paint
  **38/0**, bidi **85/0** (lib 64 + integration 21; M66: 78),
  devtools **106/0**; M11 style + geometry hashes unchanged
  (✓✓); fuzz **2000/2000, 0 panics** (slowest 15,036 µs);
  true-no-default **70/47**, failure set normalized-diff
  **identical 47/47** to M66's
  (`~/workspace/m67-logs/true-nodefault-failures.txt`).

## §5. Deviations

Plan deviations (a)–(h), all as accepted in the plan:

(a) Right-button release fires `click` (engine `Released` always
    dispatches mouseup → click; same as CDP since M37; Gate 1
    asserts mousedown/mouseup/button only).
(b) pointerDown then pointerUp on DIFFERENT targets fires `click`
    on the up target (same as CDP).
(c) No `PointerEvent`, no `mouseover`/`mouseenter`/`mouseout`/
    `mouseleave`, no `contextmenu` — M37 scope stands.
(d) `code` for punctuation outside the US-layout table is `""`.
(e) pointerMove `duration` sleeps then jumps (no interpolation);
    `pause` without duration sleeps 0.
(f) Wheel refused, not faked; element origin refused, not faked.
(g) Below-fold clicking via `page.click` cannot work (no
    `scrollIntoView`, no scrolling) — Gate 1 keeps everything
    fully in-viewport.
(h) click_count window is 500 ms, server-side constant.

New findings (the gate exposed them; all fixed in this milestone):

(i) **Shift application did not exist.** The plan's Gate 1 step 10
    premise was FALSE in the current runtime:
    `BoaRuntime::dispatch_key_event` used `key`/`text` exactly as
    passed — `keyboard.down("Shift")` + `press("a")` yielded
    keydown key `"a"` (shiftKey true) and inserted `"a"`, NOT the
    plan's expected key `"A"` / insert `"A"`. The gap is shared
    with the CDP path (ungated since M38). Fix (minimal, in the
    engine, `runtime.rs:2667`): when the shift bit is set and
    `text == key` and `key` is one lowercase ASCII char, shadow
    `key`/`text` with the uppercased char. Modifier keys
    themselves are unaffected (`text != key` for them).
    Digits/punctuation shift mapping stays a follow-up (§6).
(j) **No `IntersectionObserver` — `page.click` could not work at
    all.** The plan's §3.5 claim that `isIntersectingViewport`
    is a plain working evaluate was WRONG. The first Gate 1 run
    failed with only `Uncaught`: `ElementHandle.click` →
    `scrollIntoViewIfNeeded` → `isIntersectingViewport` evaluates
    `new IntersectionObserver(...)` — Veyra had NO such global
    (grep over `crates/` returned zero hits; probe confirmed
    `typeof IntersectionObserver === "undefined"` and the
    constructor call throws, surfacing as the "Uncaught" error —
    the CDP/BiDi `exceptionDetails.text` for an uncaught JS
    exception). Built the minimal honest subset (§1) instead of
    reporting the gate blocked. This is the same class of find as
    M66's navigation-burst invisibility.
(k) **No `SVGElement` global — the next `page.click` blocker.**
    After (j), `isIntersectingViewport` still threw: its first
    step `#asSVGElementHandle` evaluates `element instanceof
    SVGElement` (`api/ElementHandle.js:1388-1397`), and `instanceof`
    with an undefined right-hand side throws a TypeError. Fixed
    with an abstract `SVGElement` constructor whose prototype
    chains to `Element.prototype` (§1); no element is ever an
    instance (Veyra parses no SVG), so the check resolves to
    `false` instead of throwing.
(l) **`documentElement.clientWidth` / `clientHeight` were
    `undefined` — the third `page.click` blocker.** After (k),
    `clickablePoint` threw "Node is either not clickable or not
    an Element": `#clickableBox` evaluates
    `[...element.getClientRects()]` (fine — 1 rect) then
    `#intersectBoundingBoxesWithFrame` evaluates
    `document.documentElement.clientWidth/clientHeight`
    (`api/ElementHandle.js:1079-1091`); `undefined` NaNs the box
    in `intersectBoundingBox` (`Math.min(width - box.x, …)` →
    NaN → `Math.max(NaN, 0)` → NaN), the final
    `boxes.find(box => box.width > 0 …)` fails, and the box is
    null. Fixed with real getters (§1); `getClientRects` length
    1 and the spread+map shape were verified working by probe
    before the fix.
(m) **`dblclick` fired on every release with `click_count >= 2`.**
    Gate 1 step 2 (three rapid clicks: step 1's click + step 2's
    count: 2, all within the 500 ms window) fired `dblclick`
    twice; Chrome fires it once, on the second click only (a
    third rapid click is `click` with `detail` 3). Fixed in the
    engine (`== 2`, `lib.rs:2189` + doc comments :590, :2114).
    The click-count continuation across calls is CORRECT
    behaviour (Chrome's is timing-based, not call-based) — the
    test, not the server, was wrong to assume isolation: Gate 1
    now pauses 600 ms between steps 1 and 2 so step 2's
    double-click is its own sequence (details 1, 2). CDP gates
    are unaffected (they assert the dblclick TEXT, not the fire
    count; `cdp-input-mouse` sends clickCount 2 once).
(n) **Anchor navigation never existed.** Gate 1 step 12 (link
    click → navigation) timed out: the click dispatched, but
    `click_default_action` knew only form controls — no `<a href>`
    handling anywhere in the engine, CDP or BiDi. Fixed with the
    `NavigateAction` queue + drain (§1). Two sub-finds: (n1) the
    hit-test returns the deepest element, so the branch walks up
    to the enclosing anchor (a click on `<span>` inside `<a>`
    navigates); (n2) `VeyraUrl::resolve("#top")` returned the site
    root (`/`) instead of the document URL — a fragment-only
    reference must inherit path + query (RFC 3986 §5.2.2) — fixed
    in `veyra-core` (+1 unit test). Right-clicking a link
    navigates (consequence of deviation (a): the engine dispatches
    `click` for right-button releases) — recorded, not fixed.
(o) **Gate 1 test fixes (test bugs, not server bugs).** Step 2:
    the 600 ms pause (see (m)). Step 10: the keydown listener
    records the Shift keydown itself (`Shift/ShiftLeft/true`) —
    the expectation now includes it. Step 5's move target is
    (200, 10) — the button row — after the Gate 2 dead-zone lesson
    (a move below the content dispatches nothing:
    `element_from_point` returns None outside the document
    content, and the body is content-sized with no scrolling).
(p) **Gate 2 test fixes (test bugs, not server bugs).** (F) the
    server click-count is stateful across calls: Phase D's click
    continued the count (detail 3, dblclick 2) — correct server
    behaviour; the test now pauses 600 ms (a separate pause call)
    before Phase F so the 500 ms window expires. (G) a move to
    (50,50) hit NOTHING (dead zone, see (o)) — the test now moves
    inside the button (centre from `getBoundingClientRect`,
    relative +(5,2)); the same phase also needed a 0.001 numeric
    tolerance for a 1-ULP float difference (`11.600000381469727`
    vs `...728`, layout f32 round-trip). (H) the hold's own Shift
    keydown was in `window.__keys` — the test resets the log after
    `releaseActions`.

## §6. Tier 2 (named, NOT built)

- `input.setFiles` (§7.9.3.3) — out of scope per plan; Gate 2
  phase I asserts it stays unimplemented.
- Element origin for `performActions` (Tier 2 in plan §3.4).
- Wheel source (refused honestly; a real wheel needs scrolling,
  which does not exist).
- Shift mapping for digits/punctuation (only lowercase letters
  shift-apply today).
- `IntersectionObserver` Tier 2: re-delivery on layout/viewport
  changes, `rootMargin` application, threshold-crossing filtering.
- `clientWidth`/`clientHeight`: subtract computed border widths
  (padding-box, Chrome-exact).
- Anchor `target` (`_blank` / named contexts), `download`
  attribute, `data:` links, `hashchange` on real fragment
  navigation, `scrollRestoration` behaviour.
- Right-click on a link navigating (deviation (a) consequence).
- Clicks on descendants of form controls (`<button><span>`) —
  the same deepest-target gap the anchor branch walks around,
  still open for submit/reset controls.
- Real scrolling / `Element.scrollIntoView` (deviation (g)).
- `input.performActions` on a never-navigated blank tab / detached
  contexts: untested beyond the validation errors.
- `DOMPoint`/`DOMMatrix` serializer treatment (only `DOMRect` got
  a `returnByValue` branch, M58) — untouched by this milestone.

## §7. Parent verification

(1) **The plan's "NO engine change" premise was wrong — same class of
find as M66's navigation-burst invisibility.** The gate exposed four
missing engine capabilities, all fixed in this milestone and all
verified real by parent code reads (not just by the gates passing):

- Shift application never existed (`runtime.rs:2667`): the fix
  shadows `key`/`text` with the uppercased char BEFORE `base` is
  built, so keydown, keypress and the insertion all see `"A"`.
  Digits/punctuation shift mapping stays a follow-up.
- No `IntersectionObserver` (`intersection.rs`, 668 lines): the
  entry numbers are REAL — the layout-hook border box intersected
  with the live viewport, ratio = inter-area / target-area, the
  zero-area rule, the empty-rect-at-origin rule, `rootBounds` =
  viewport, `time` from the performance clock. Synchronous
  initial delivery is the documented deviation (no observer task
  queue). It never reports a ratio it did not compute.
- No `SVGElement` global (`bindings.rs:6380`): abstract
  constructor, prototype chaining to `Element.prototype`; no
  element is ever an instance (Veyra parses no SVG), so the
  driver's `instanceof` resolves to `false` instead of throwing.
- No `clientWidth`/`clientHeight` (`bindings.rs:2741`): real
  layout-hook border-box getters; no hook → `TypeError` (like
  `getBoundingClientRect`); no box → 0. Deviation: Chrome's is
  the padding-box width; Veyra returns the border-box width —
  exact for borderless elements including `documentElement`.
- Anchor navigation never existed (`form.rs:651` branch +
  `lib.rs:1525` drain): a `NavigateAction` queue with a
  single-take drain in `after_js_for` (the M57/M66 shape);
  the enclosing-anchor walk (the hit-test returns the deepest
  element); plain same-tab GET only; non-http(s) schemes are a
  no-op; a resolved URL equal to the document URL is a no-op.
  `VeyraUrl::resolve("#top")` now inherits path + query per
  RFC 3986 §5.2.2 (`core/url.rs:78`); `to_display()` rebuilds
  from parts without the fragment, so the same-document check
  holds. Right-clicking a link still navigates (deviation (a)
  consequence, recorded in §6).
- `dblclick` fired on every release with `click_count >= 2`
  (`lib.rs:2189`, now `== 2`): a third rapid click is `click`
  with `detail` 3 and fires no second `dblclick` — Chrome's
  behaviour. The click-count continuation across calls is
  correct (timing-based, not call-based).

(2) **`input.rs` verified by read.** Whole-call validation first
(`extract_actions` :501 — malformed beats unsupported), tick
execution `0..max_len` across sources in call order, per-
(session, context) state in `Session.input_states`
(`session.rs:107`, init :122), the click-count rule (same button
+ same rounded position + within 500 ms → +1, else 1;
`next_click_count` :839), the PUA table covering Puppeteer's
table including F1–F12 and Meta, and release undo. Dispatch arms
at `dispatch.rs:3748`/`3773`, `parse_input_context` at :3729.
No engine dispatch function, no CDP code, no `protocol.rs`,
no pump code was changed for the two commands themselves.

(3) **Parent gate runs (own, idle VM, sequential).** Builds
debug + release exit 0. Gate 0: bidi lib **64/64**, js lib
**125/125**, core lib **14/14** — all match the builder exactly.
Gate 1 `puppeteer-input-bidi.mjs`: **ALL STEPS OK, 33
assertions** (34 ` OK` lines including the summary line).
Gate 2 `raw-input-bidi.mjs`: **ALL STEPS OK, exit 0** — 10
printed OK lines plus the silent error-path phases (B/C/I
assert via `expectError` and print nothing on success). Gate 3:
**21/21 PASS** in the parent run (own logs in
`~/workspace/m67-logs-v/`).

(4) **Gate 2 tally note.** The builder's phase table totals 24
assertions (A2 B10 C3 D2 E1 F3 G1 H1 I1). A line-level count of
`expectError`/`expectSuccess` call sites in the script is 28,
three of which are setup (`session.new`,
`browsingContext.create`, `navigate`), leaving 25 — the
one-count difference is in the tally, not in the gate: the
script exits 0, so every expect passed. The headline number
(24) is the builder's table; the gate result (ALL STEPS OK)
is parent-verified.

(5) **Regressions (parent run, own logs).** Runner **69/70** +
raw **8/8** = 77/78, effective **78/78**. The single runner
failure is `playwright-wikipedia.mjs` — `page.goto: Timeout
10000ms exceeded` (log `reg-playwright-wikipedia.mjs.log:1`),
proven environmental by the release 30 s copy:
`{"ok":true,"ms":4198,"title":"Internet - Wikipedia"}` (log
`wikipedia-30s-parent.log`; the copy changed only the four
`10_000` → `30_000` sites, diff-verified, and was deleted
after). The builder's run was 68/70 (early-dcl + wikipedia);
in the parent run `playwright-early-dcl.mjs` passed — it is
the known title-read race, not a regression. No other
regression moved.

(6) **Battery (parent run, 2026-11-11 17:10–17:21 WIB, exit 0).**
Default **1167/0**, real-text **1187/0**, no-default **1166/1**,
stub **45/0**, paint **38/0**, bidi **85/0**, devtools **106/0**,
M11 style + geometry hashes unchanged (✓✓), fuzz **2000/2000,
0 panics** (slowest 17,091 µs), true-no-default **70/47** with
the failure set normalized-diff **identical 47/47** to M66's.
The +16 over M66 (1151/1171/1151) is exact: +7 bidi lib tests
+9 js lib tests. The single no-default failure is the known
`m12_probe_layouts_stay_out_of_phases` probe-counter race —
it passed in isolation in the parent run, the same flake the
builder's default phase hit (their default was 1166/1, their
no-default 1167/0 — the totals are identical, the flake just
landed in a different phase). Every count matches the
builder's battery exactly.
