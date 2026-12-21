# M38 Evaluation — Keyboard (`fill` / `type` / `press` + two M37 fixes)

**Status: DIGAS** (implementation done by subagent; parent verification pending — see §7)
**Plan:** `docs/M38_PLAN.md`
**Date:** 2026-11-09

## §1. What was built

The full Playwright keyboard path, end to end: the driver-side
actionability checks (`visible` / `enabled` / `editable` /
`non-inert`), the focus model (`document.activeElement`,
`HTMLElement.focus()` / `blur()`), the input value model
(`value` / `type` / `selectionStart` / `selectionEnd` /
`select()` / `setSelectionRange()`), `KeyboardEvent` +
`InputEvent`, the engine editing primitives
(`BoaRuntime::insert_text`, `BoaRuntime::dispatch_key_event`),
and the real CDP arms `Input.dispatchKeyEvent` +
`Input.insertText`. Plus the two small fixes El approved at
03:38:37 WIB ("Sekalian perbaiki"): the UA-sheet `button` rule
and `DOM.resolveNode` by `objectId`.

### JS — focus model (`crates/veyra-js/src/bindings.rs`, `runtime.rs`)

- **`HostState.active_element: Option<NodeRef>`**
  (runtime.rs) — `None` means the document body is the
  focused element. `document.activeElement` returns the
  focused node, or `<body>` when `None`, or `null` when the
  document has no body.
- **`HTMLElement.focus()` / `blur()`** in
  `build_element_proto` (M36 pattern). `focus()` is a no-op
  on a node that is not focusable (not
  `input`/`textarea`/`select`/`button`, not an `<a href>`,
  no `tabindex`, no `contenteditable` attribute), on a
  `disabled` control, and on a node that is not in the
  document. Focusing an already-focused element is a no-op
  — NO re-dispatch (the driver calls `focus()` twice in
  `focusNode`). Focusing a new element blurs the old one
  first: `blur` + `focusout` (bubbles) on the old, then
  `focus` + `focusin` (bubbles) on the new. `focus`/`blur`
  do NOT bubble (spec); `focusin`/`focusout` bubble. All
  dispatches go through the ONE walk
  (`dispatch_event_at_node`, M28) — no second walk.
- **`change` fires on blur when the value moved since focus**
  (Chrome behavior; plan §3.1 extension — see §3.2). The
  order is `change` → `focusout` → `blur` (spec unfocusing
  steps). Tracked via `InputState.value_at_focus`, captured
  at focus time and compared at blur.
- **`document.hasFocus()`** — returns `true` always (single
  active document; honest single-window behavior). NOT in
  plan §3.1 — required by the driver's `focusNode` path
  (see §3.1).
- **`Node.getRootNode()`** — returns the topmost ancestor
  (self when parentless). The `composed` option is
  accepted-ignored (no shadow DOM). NOT in plan §3.1 —
  required by the driver (see §3.1).

### JS — input value model (`crates/veyra-js/src/bindings.rs`, `runtime.rs`)

- **`HostState.input_state: HashMap<usize, InputState>`**
  (runtime.rs:434), keyed by node pointer (the M7
  `listeners` pattern). `InputState { value,
  selection_start, selection_end }` plus three internal
  fields beyond the plan's listed shape: `anchor`
  (selection direction, needed for correct Shift+arrow
  behavior), `default_value`, `value_at_focus` (see above).
  Lazy init: `<input>` → the `value` attribute (or `""`);
  `<textarea>` → its `textContent`. Caret positions are
  CHAR indices (see §3.6).
- **Accessors on the element proto** (tag check, M36
  pattern): `value` get/set (set dispatches NO event —
  spec; set moves the caret to the end; `type=number` +
  non-numeric value → `""`, Chrome sanitization);
  `type` (input only): the `type` attribute lowercased,
  default `"text"` when absent; `defaultValue`: the `value`
  attribute (input) / initial textContent (textarea);
  `selectionStart` / `selectionEnd` get/set (clamped to
  the value length; setting `selectionStart >
  selectionEnd` collapses both to that value, per spec);
  `setSelectionRange(start, end)`; `select()` (start 0,
  end = length). On a non-input/textarea element,
  `select()` / `setSelectionRange` throw `TypeError`
  (Chrome: `InvalidStateError` — recorded error-naming
  deviation, same class as M24); `value` /
  `selectionStart` read `undefined` there and the value
  setter is a silent no-op (see §3.5).
- **`select()` / `setSelectionRange` work on `type=number`
  inputs** — deviates from strict Chrome (selection API is
  restricted on `number`) but REQUIRED by the driver's fill
  path (`selectText` calls `input.select()` for number
  inputs too; throwing there would break `fill`). See §3.4.

### JS — `KeyboardEvent` + `InputEvent` (`bindings.rs`, `runtime.rs`)

- **`KeyboardEvent`** — constructor `new
  KeyboardEvent(type, init?)` + prototype chaining to
  `Event.prototype` (there is NO `UIEvent` in Veyra;
  `instanceof Event` is `true` — recorded). Accessors:
  `key`, `code`, `keyCode`, `charCode`, `which` (=
  `keyCode`), `location`, `repeat`, `ctrlKey` / `shiftKey`
  / `altKey` / `metaKey`, `getModifierState(mod)`.
  Calling without `new` is a `TypeError`; a missing type
  is a `TypeError`. A plain `Event` has no keyboard
  fields (`undefined`, as in Chrome).
- **`InputEvent`** — constructor `new InputEvent(type,
  init?)` + prototype chaining to `Event.prototype`.
  Accessors: `data`, `inputType`, `isComposing` (always
  `false` — no IME/composition).
- **`EventState`** gained the keyboard/input fields
  (runtime.rs), and `EventState::new(event_type, bubbles,
  cancelable, composed)` (M37) remains the single
  construction point.

### Engine editing (`crates/veyra-js/src/runtime.rs`, `crates/veyra-engine-api/src/lib.rs`)

- **`BoaRuntime::insert_text(text) -> bool`**
  (runtime.rs:2067). Target = `active_element` when it is
  a text-like input/textarea; otherwise Ok with no action
  (Chrome: no-op). Order: dispatch `beforeinput`
  (`InputEvent`, `data=text`, `inputType="insertText"`,
  cancelable) on the target → if `defaultPrevented`,
  stop (NO insertion, NO `input`) → replace the selection
  with the text, caret after the text → dispatch `input`
  (same shape). Returns `false` when there is no editable
  target.
- **`BoaRuntime::dispatch_key_event(kind, key, code, text,
  vk_code, location, modifiers_mask)`**
  (runtime.rs:2115). Target = `active_element`, or
  `<body>` when `None`. CDP mask: 1=Alt, 2=Ctrl, 4=Meta,
  8=Shift → the `*Key` inits + `getModifierState`.
  `KeyDown` / `RawKeyDown`: dispatch `keydown`
  (`KeyboardEvent`, bubbles, cancelable, composed;
  `keyCode` = `vk_code`; `charCode` = 0). A modifier key
  (Shift/Control/Alt/Meta) → event only, no edit. A
  non-empty printable `text` (one char): dispatch
  `keypress` (`charCode` = the char; Enter → 13), then
  `beforeinput` (`inputType="insertText"`, cancelable; if
  prevented → stop) → insert the char at the caret →
  dispatch `input`. Enter in a textarea:
  `inputType="insertLineBreak"`, insert `"\n"`; Enter in a
  single-line input: NO insertion. `Backspace`: delete the
  selection, or one char before the caret →
  `beforeinput`/`input` (`inputType=
  "deleteContentBackward"`). `Delete`: delete the
  selection, or one char after the caret →
  `inputType="deleteContentForward"`. `ArrowLeft` /
  `ArrowRight` / `Home` / `End`: move the caret (±1 / to
  the end); with Shift in the mask → extend the selection
  (the moving end moves, the other stays). NO
  `beforeinput`/`input`. `ArrowUp` / `ArrowDown`:
  single-line input → no-op; textarea → move a line
  (string math over `\n`, column preserved). `Tab`,
  `Enter` (non-textarea), `Escape`, F-keys, etc. → keydown
  only (NO focus traversal, NO form submit — §8). A
  prevented `keydown` suppresses the keypress + the edit
  (Chrome default-action suppression). `KeyUp`: dispatch
  `keyup` only. `Char`: insertion like `insert_text`
  (no key event).
- **`Engine::dispatch_key_event` / `Engine::insert_text`**
  (engine-api lib.rs:971/992): forward to the runtime
  when present; no runtime → Ok, no action. The edit
  logic lives in `BoaRuntime` (it owns `HostState` + the
  Boa context); the engine only routes, via a new
  `EngineCommand` — the `DispatchMouseEvent` pattern
  from M37, because the engine is `!Send`.

### DevTools (`crates/veyra-devtools/src/server.rs`, `actor.rs`)

- **`Input.dispatchKeyEvent`** (server.rs:2073): params
  `type` (`keyDown` / `rawKeyDown` / `keyUp` / `char`),
  `key`, `code`, `text`, `unmodifiedText` (accepted,
  ignored — `text` is used), `windowsVirtualKeyCode`
  (default 0), `location` (default 0), `modifiers`
  (default 0), `commands` (macOS — accepted, ignored,
  recorded). Any other `type` → error.
- **`Input.insertText`** (server.rs): param `text`
  (required string; missing → error). The reply is `{}`
  either way (Chrome-like); the actor returns whether
  anything was inserted, but the server arm maps it to
  `{}` — the bool is not exposed in the CDP result.
- **`Input.dispatchTouchEvent` stays unimplemented** — the
  CDP fallback for an unarmed method (`METHOD_NOT_FOUND`
  -32601, "Method not found"; the "unknown method" string
  belongs to the BiDi server, not CDP).
- **Actor:** `EngineCommand::DispatchKeyEvent` +
  `InsertText` (actor.rs:267, 702, 728) +
  `EngineActor::dispatch_key_event` / `insert_text`.

### The two small fixes (M37 §7, approved by El 03:38:37 WIB)

- **UA sheet** (veyra-style computed.rs:88): ONE rule
  added after the `img` rule —
  `button { display: inline-block; }`. No other rule
  added, per plan §3.5. A bare `<button>` now honours
  `width`/`height` (Chrome: `inline-block`).
- **`DOM.resolveNode` by `objectId`** — threaded through
  the arm (server.rs:1895) → actor (actor.rs:212/613/1037) →
  engine (`dom.rs:533` → `dom_resolve_target`, dom.rs:398):
  the `EngineCommand::DomResolveNode` variant gained an
  `object_id` field. A call with `objectId` only now
  resolves the node; before, the arm discarded the
  `objectId` and the call errored with "no nodeId,
  backendNodeId or objectId given".

## §2. Driver evidence (playwright-core 1.65.0, re-verified)

All offsets are into `lib/coreBundle.js` in
`crates/veyra-devtools/tests/client/node_modules/
playwright-core/` (the same copy the gates run against).

- **`_fill`** (:21871): checkElementStates
  `["visible","enabled","editable","non-inert"]` →
  `injected.fill(node, value)`. Input type
  color/date/time/datetime-local/month/range/week →
  `input.focus()`, `input.value = value`, dispatch `input`
  + `change` → `"done"`. Input text-like / textarea →
  `selectText` → `"needsinput"` → driver
  `keyboard.insertText(value)` → **`Input.insertText`**
  (or `press("Delete")` when the value is empty). Not an
  input/textarea/contenteditable → throw.
  `"editable"` = `elementState` → `getReadonly`: INPUT /
  TEXTAREA / SELECT → `hasAttribute("readonly")` (Veyra
  HAS); `isContentEditable` — Veyra does NOT have
  (`typeof` undefined → falsy → the contenteditable branch
  is skipped; fill on contenteditable is out of scope,
  §8).
- **`selectText`** (:1131973): input → `input.select()` +
  `input.focus()`; textarea → `selectionStart = 0`,
  `selectionEnd = value.length`, `focus()`. The
  contenteditable branch uses `document.createRange()` +
  `defaultView.getSelection()` — BOTH absent in Veyra
  (confirms §8).
- **`_type` / `_press`** (22031/22049): `_focus` →
  `injected.focusNode`: `node.focus()` ×2; when the input
  was not previously focused → `input.setSelectionRange(0,
  0)` (try/catch — must EXIST and work; the driver
  determines the caret position, Veyra only executes).
  `_activelyFocused` (:1133063) calls
  `node.getRootNode().activeElement` and
  `node.ownerDocument.hasFocus()` — BOTH were missing in
  Veyra before M38 (a grep for `hasFocus|getRootNode` in
  bindings.rs returned NO matches). Without them every
  `type` / `press` would throw a TypeError. See §3.1.
- **`keyboard.type`** (:22882): each char in the US layout
  → `press(char)` (down+up); other chars →
  `insertText(char)`. **`keyboard.press`** (:22898): down
  modifier, down key, up key, up modifier.
- **`RawKeyboardImpl`** (crInput.ts): keydown →
  `Input.dispatchKeyEvent` type `keyDown` (with `text`)
  or `rawKeyDown`, params `key` / `code` / `text` /
  `unmodifiedText` / `windowsVirtualKeyCode` / `location` /
  `modifiers`; keyup → `keyUp`; `sendText` →
  `Input.insertText`.
- **The driver NEVER dispatches `change` in the fill path:**
  the single `dispatchEvent(new Event("change"` in the
  bundle is the set-value-type branch of injected `fill`
  only. `_fill` → `"needsinput"` → `keyboard.insertText`
  only. The plan §5 step 1 expectation ("input + change
  each 1×") is satisfiable ONLY because `change` fires on
  blur — see §3.2.
- **Visibility** (`computeBox`, :938383): `rect.width > 0
  && rect.height > 0` after the style checks. An unstyled
  `<input>` / `<textarea>` lays out **0 high** in Veyra
  (no intrinsic form-control size yet — see §3.3), so the
  driver calls it "not visible" and `fill` times out.
  This is what the first Gate 1 run proved (see §5).

## §3. Design decisions (deviations from the plan, with reasons)

### §3.1 `document.hasFocus()` + `Node.getRootNode()` added (not in plan §3.1)

The driver's `focusNode` path needs both:
`_activelyFocused` reads
`node.getRootNode().activeElement` and calls
`node.ownerDocument.hasFocus()`. Neither existed in
Veyra. `getRootNode()` returns the topmost ancestor
(self when parentless); `composed` is accepted-ignored
(no shadow DOM). `hasFocus()` returns `true` always
(single active document — the honest single-window
behavior). Both are small, spec-shaped, and tested
(§4). Without them, `locator.type()` / `press()` throw
a TypeError before any key reaches the engine.

### §3.2 `change` fires on blur when the value moved since focus (plan §3.1 extension)

Chrome fires `change` at blur time when the value
changed since the element gained focus. The plan did
not list it, but the plan's own Gate 1 step 1/2
expectations ("input 1×, change 1×" after filling #name
then #bio) are only satisfiable this way, because the
driver never dispatches `change` itself (§2). Implemented
via `InputState.value_at_focus` (captured at focus, compared
at blur in `blur_focused`); order is `change` →
`focusout` → `blur` (spec unfocusing steps). Gate 1 asserts
`change == 1` AFTER step 2, not during step 1 — the
comment in the script says so.

### §3.3 Gate 1 fixture gives the inputs explicit sizes (NOT an engine change)

The first Gate 1 run failed at step 1: `fill #name`
timed out with "element is not visible". A raw-CDP probe
(temporary script, deleted after use) showed why:

| element | computed `display` | `checkVisibility()` | rect |
|---|---|---|---|
| `#name` input | `inline` | `true` | 800×0 |
| `#bio` textarea | `inline` | `true` | 0×0 |
| `#btn` button | `inline-block` | `true` | 200×100 at (0,0) |

The style side is fine (`visibility: visible`, not
`display: none`); the geometry is the blocker: an
unstyled `<input>` / `<textarea>` has **zero height**
in Veyra — there is no intrinsic form-control size
(Chrome renders inputs at ~170×20 from its UA sheet /
form-control rendering; Veyra has neither). The fix
chosen is fixture-side, not engine-side: the Gate 1
fixture stylesheet declares `input, textarea {
display: inline-block; width: 200px; height: 30px; }`
— the same approach the M37 click gate used for `#btn`
(explicit `display:block;width:200px;height:100px` to
work around the UA gap). Adding `input`/`textarea`
intrinsic sizing to the ENGINE would have violated plan
§3.5 ("SATU aturan `button` — jangan tambah aturan
lain") and is a real engine gap of its own (form-control
layout), not the keyboard path this milestone proves.
Recorded in §6/§8. The probe also showed the inputs'
rect y = **-17.2** in this fixture (baseline alignment
against the 100-tall button on the same line pushes the
30-tall boxes above the line top) — a pre-existing layout
quirk for mixed-height inline-blocks, NOT M38 scope;
fill/type/press never use the mouse, so it cannot affect
this gate. The button's box is exactly (0,0,200,100).

### §3.4 `select()` / `setSelectionRange` work on `type=number` inputs

Strict Chrome restricts the selection API on `number`
inputs (it throws). The driver's `selectText` calls
`input.select()` for number inputs too, so throwing
there would break `fill` on `<input type="number">`
(Gate 1 step 3). Veyra allows it — a deliberate,
documented deviation, in the same spirit as the
M36 `arg_string` correction (match what the driver
actually needs, not a stricter reading of Chrome).

### §3.5 Value setter on a non-input/textarea is a silent no-op

Chrome would create an own JS property (`div.value = x`
then reads back `"x"`). Veyra's shared element-proto
accessor swallows the set (the getter returns
`undefined`, the setter does nothing). Documented in
code + test (`selection_api_throws_on_non_input`).
A proper own-property fallback would need the accessor
to distinguish "has an input model" from "plain
element" at set time; out of scope for M38.

### §3.6 Caret positions are CHAR indices

`selectionStart` / `selectionEnd` / `anchor` count Rust
`char`s, i.e. Unicode scalar values — NOT UTF-16 code
units. For BMP text they coincide with the spec's
UTF-16 indices; for astral characters (emoji, etc.)
they differ. Documented limitation in the `InputState`
docs; a UTF-16-indexed caret model is a separate piece
of work.

### §3.7 `keypress` charCode for Enter is 13; `beforeinput` for Backspace/Delete carries `data: null`

Per spec, `keypress` for Enter has `charCode` 13.
`beforeinput` for a deletion has no inserted data, so
`data` is `null` (not `""`). A prevented `keydown`
suppresses the keypress + the edit (Chrome
default-action suppression). `keyUp` dispatches `keyup`
only. `Input.insertText`'s CDP reply is `{}` either way
(Chrome-like); the actor's bool is not exposed.

### §3.8 Focusability additions beyond plan §3.1

All Chrome behavior, all tested: `disabled` controls
are never focusable; `focus()` on a node not in the
document is a no-op; `activeElement` falls back to
`<body>` when the focused node was removed from the
document.

## §4. Test results (subagent's own runs)

New tests: 49 total (28 veyra-js + 14 engine-api + 7
devtools integration, incl. the 2 small-fix tests).

- `crates/veyra-js/tests/keyboard_event.rs` (NEW, 8):
  constructor fields + `which` alias, defaults,
  `instanceof Event` + plain `Event` has no `key`,
  `getModifierState`, requires `new` + type, `InputEvent`
  data/inputType/isComposing + defaults, `InputEvent`
  `instanceof Event`, a dispatched `KeyboardEvent`
  reaches a listener. **8/8, first run green.**
- `crates/veyra-js/tests/focus.rs` (NEW, 11):
  `activeElement` defaults to body, `hasFocus` true,
  `getRootNode` returns the document + a detached node
  returns itself, focus dispatches `focus` then `focusin`
  with body focus NOT firing, double focus is a no-op,
  non-focusable + disabled are no-ops, a link with `href`
  is focusable, blur dispatches `change` → `focusout` →
  `blur` in order, blur without a change fires no `change`,
  blur of an unfocused element is a no-op + blur of a
  focused element clears to body, a removed node falls
  back to body. **11/11, first run green.**
- `crates/veyra-js/tests/input_value.rs` (NEW, 8):
  initial value + caret at end, value setter fires no
  event + caret to end, `defaultValue` survives edits,
  `type` defaults/lowercases + textarea `type` is
  `undefined`, number sanitization incl. `'Infinity'` →
  `''`, selection range clamps/collapses incl. the
  setter cross-collapse, `select()` selects all,
  selection API throws on a div + `value` /
  `selectionStart` are `undefined` + set is a no-op.
  **8/8, first run green.**
- `crates/veyra-engine-api/tests/keyboard.rs` (NEW, 14):
  `insert_text` replaces the selection + events,
  `insert_text` without a target is a no-op, keydown char
  full sequence keydown→keypress→beforeinput→input→keyup,
  Backspace deletes before the caret, Delete removes after
  the caret + Backspace at 0 deletes nothing and fires no
  `input`, ArrowLeft+Shift extends the selection,
  ArrowLeft collapses the selection to its start, Enter in
  a textarea inserts `"\n"` via `insertLineBreak`, Enter in
  a single-line input inserts nothing, a prevented
  `beforeinput` blocks insertion, ArrowUp/Down move lines
  in a textarea, Home/End move the caret, Tab dispatches
  keydown only, a modifier key dispatches keydown only.
  **14/14, first run green.**
- `crates/veyra-js/tests/computed_style.rs` (+1):
  `ua_sheet_gives_bare_button_inline_block` (fixture
  gained `<button id="bare-btn">`). **9/9** (8 old + 1
  new).
- `crates/veyra-devtools/tests/integration.rs` (+7):
  `input_dispatch_key_event_types_char`,
  `input_insert_text_replaces_selection`,
  `input_dispatch_key_event_backspace_deletes`,
  `input_dispatch_key_event_unknown_type_errors`,
  `input_insert_text_requires_text`,
  `dom_resolve_node_by_object_id`,
  `ua_sheet_bare_button_has_size`. The `input_*` subset
  ran **11/11** (6 old mouse + 5 new keyboard);
  `dom_resolve_node_by_object_id` **1/1**;
  `ua_sheet_bare_button_has_size` **1/1**.

Full battery (sequential, own runs — see
`~/workspace/m38-logs/`):

- Default `cargo test --offline`: **757/757, exit 0, 0
  warnings** (`m38-logs/test-default-rerun.txt`; 71
  "test result: ok" lines). The FIRST run
  (`m38-logs/test-default.txt`) stopped at 646 passed +
  1 failed on the KNOWN flake
  `m12_probe_layouts_stay_out_of_phases`
  (probe-counter race, recorded since M28 — hit in M28
  default, M30 no-default, M33 agent's no-default run 1,
  M34 parent's real-text run 1, M36 parent's real-text
  runs 1+3). Isolated re-run: **3/3 green**
  (`m38-logs/flake-m12-isolated.txt`); full re-run:
  **757/757 green** — NOT a regression, same standing
  protocol as M28/M30/M34/M36. Expected count:
  708 (M37 baseline) + 49 new = 757. ✓
- Real-text `cargo test --offline --features real-text`:
  **777/777, exit 0** (`m38-logs/test-real-text.txt`;
  71 "test result: ok" lines). Expected: 728 (M37
  baseline) + 49 new = 777. ✓ First try, no flakes.
  The 1 warning line is the KNOWN pre-existing
  `veyra-paint` tests/raster.rs:241 `unused_mut`
  (recorded since M36, not M38).
- No-default `cargo test --offline --no-default-features`:
  **757/757, exit 0** (`m38-logs/test-no-default.txt`;
  71 "test result: ok" lines). The 16 warning lines are
  the KNOWN pre-existing no-default veyra-cli fuzz-helper
  dead-code warnings (bench.rs `random_*` / `*_B64` /
  unused imports — recorded since M36, not M38).
- `cargo test -p veyra-paint --offline`: **35/35, exit 0**
  (`m38-logs/test-paint.txt`; lib 8 + display_list 17 +
  raster 10). Plus engine-api `tests/paint.rs` **5/5** in
  the workspace run — paint-named total **40/40**, the
  same as the M37 baseline (the "paint 40" baseline
  counts both; per-crate paint alone is 35).
- `cargo test -p veyra-bidi --offline`: **28/28, exit 0**
  (`m38-logs/test-bidi.txt`; lib 13 + integration 15).
- `cargo test -p veyra-devtools --offline`: **87/87,
  exit 0** (`m38-logs/test-devtools.txt`; lib 5 +
  integration 82). M37 baseline 80 (lib 5 + integration
  75) + 7 new = 87. ✓
- Stub `cargo test -p veyra-js --no-default-features`:
  **9/9, exit 0** (`m38-logs/test-stub.txt`).
- Individual suites (all inside the default re-run,
  `m38-logs/test-default-rerun.txt`): window_events
  **20/20**, node_dispatch **12/12**, node_global
  **12/12**, raf_rect **9/9**, matches_closest **8/8**,
  mouse_event **10/10**, computed_style **9/9** (8 old +
  1 new), element_from_point **5/5**, hit_test **4/4**.
- Release build + fuzz `./target/release/veyra fuzz
  --iterations 2000 --seed 42`: **2000/2000, 0 panics**,
  slowest iteration 2,373 µs (#1832), exit 0
  (`m38-logs/fuzz.txt`; release build clean in 2m 32s).
- M11 hash tests (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged`): **both ok**
  (`m38-logs/test-m11-style.txt`,
  `m38-logs/test-m11-geometry.txt`) — hashes byte-identical.

M11 hash safety (checked before running): the style
hash fixtures contain no `<button>` (divs/p/a/nav only);
the layout hash fixtures contain no `<button>` (`grep -c
button` in veyra-layout/src/layout.rs = 0). `hit_test.rs`
(M37) uses `#btn { display: block; ... }` — an author
rule wins over the UA sheet, unaffected. The UA change
cannot move the M11 hashes — but the hash tests are
still run as part of the battery.

`cargo check --offline` (whole workspace): clean, 0
warnings, after 3 compile fixes: `parent` is a `Weak` —
use the `parent_node()` helper in `is_connected_node` /
`getRootNode`; the `input_data` getter borrow — bind the
clone to a local first; unused `ctx` in 4 closures →
`_ctx`.

## §5. Gates

All gate scripts run from
`crates/veyra-devtools/tests/client/` after a full
`cargo build --offline` (the scripts do not rebuild the
binary).

### Gate 1 — Playwright `playwright-keyboard.mjs` (NEW)

**GREEN, exit 0** (own run,
`~/workspace/m38-logs/gate1-playwright-keyboard.txt`):

```
[playwright-keyboard] fill #name OK: value=Elfan input=1
[playwright-keyboard] fill #bio OK: value=hello #name change=1
[playwright-keyboard] fill #age OK: value=25
[playwright-keyboard] type '!' OK: value=!Elfan
[playwright-keyboard] ArrowRight x2 + Backspace OK: value=!Efan
[playwright-keyboard] press Enter OK: keys include down:Enter, up:Enter
[playwright-keyboard] disabled.fill throws "not enabled" OK
[playwright-keyboard] readonly.fill throws "not editable" OK
[playwright-keyboard] bare button boundingBox OK: 200x100 at (0,0)
{"ok":true,"value":"!Efan"}
```

The caret behavior is exactly the plan's §5 step 4/5
derivation, and it is the DRIVER's behavior, not an
append assumption: steps 2–3 fill #bio/#age, which focus
those elements and unfocus #name, so at step 4
`wasFocused=false` and `focusNode` resets the caret to
0 via `setSelectionRange(0, 0)` → `'!'` lands at the
FRONT (`"!Elfan"`, not `"Elfan!"`). Step 5: caret 1
after the insert; ArrowRight ×2 → caret 3; Backspace
deletes index 2 (`'l'`) → `"!Efan"`.

The FIRST Gate 1 run failed at step 1 (`fill #name`
timed out: "element is not visible") — see §3.3 for the
probe, the root cause (unstyled inputs lay out 0 high),
and why the fix is fixture-side.

### Gate 2 — raw CDP `cdp-input-keyboard.mjs` (NEW)

**GREEN, exit 0** (`{"ok":true}`,
`~/workspace/m38-logs/gate2-cdp-input-keyboard.txt`):
`Input.insertText` (select-all then insert `'X'` →
value `'X'`, beforeinput+input once) +
`Input.dispatchKeyEvent` (keydown `'!'` → `'!Elfan'`
with the full key sequence; Backspace at caret 3 →
`'!Efan'` with the `deleteContentBackward` sequence) +
unknown type error + missing text error +
`DOM.resolveNode` with `objectId` only → node +
`callFunctionOn` tagName `'INPUT'` +
`Input.dispatchTouchEvent` stays unimplemented
(`METHOD_NOT_FOUND` -32601 "Method not found").

Two script corrections made while running it (the CODE
was right, the expectations/comments were wrong):
(1) step 3 originally set the caret to 4 and expected
`'!Efan'` — wrong arithmetic: caret 4 deletes index 3
(`'f'`) → `'!Elan'`; fixed to caret 3, which deletes
index 2 (`'l'`) → `'!Efan'`; (2) step 7 originally
expected the error message `"unknown method"` — that
string belongs to the BiDi server; CDP's fallback for an
unarmed method is `"Method not found"` (server.rs:2969),
verified from source.

### Regressions (NOT modified, must stay green byte-identical)

- `playwright-dom-mo.mjs`: **GREEN, exit 0,
  byte-identical M34/M35** —
  `{"ok":true,"text":"Target text","liCount":3,
  "lateText":"Late text","box":{"x":0,"y":0,"width":200,
  "height":100},"hiddenBox":null}`
  (`m38-logs/regression-playwright-dom-mo.txt`).
- `playwright-stable.mjs`: **GREEN, exit 0,
  byte-identical M36** — `waitForElementState(stable)
  OK`, rect 200×100, rAF ts=4852.64,
  `performance.now()` 4852.64 → 4960.98
  (`m38-logs/regression-playwright-stable.txt`).
- `playwright-click.mjs`: **GREEN, exit 0,
  byte-identical M37** — `{"ok":true,"count":"5"}`
  (`m38-logs/regression-playwright-click.txt`).
- No stray servers after the runs (`ps aux | grep
  "[v]eyra"` clean).

## §6. Known gaps & deviations (recorded, not hidden)

1. **No intrinsic form-control size.** An unstyled
   `<input>` / `<textarea>` lays out 0 high (and an
   unstyled `<input>` stretches to the full line width,
   800 in the probe). Chrome gives inputs an intrinsic
   size (~170×20) via its UA sheet / form-control
   rendering. Consequence: any driver actionability check
   (`visible`) fails on unstyled inputs. The M38 gates
   work around it fixture-side (§3.3). A real fix needs
   form-control layout — a separate milestone, not M38.
2. **Baseline quirk:** in the Gate 1 fixture the 30-tall
   inputs sit at y=-17.2 (above the line top) next to the
   100-tall button — mixed-height inline-block baseline
   alignment. Pre-existing layout behavior, not M38
   scope; keyboard actions never use the mouse.
3. **Contenteditable:** `isContentEditable` is absent, so
   `fill`/`type` on a contenteditable element throws
   "not an `<input>`...". The driver's contenteditable
   branch also needs `document.createRange()` +
   `defaultView.getSelection()` — both absent.
4. **`select()` / `setSelectionRange` on `type=number`**
   allowed (Chrome throws) — §3.4, driver-required.
5. **Value setter on a non-input/textarea is a silent
   no-op** (Chrome creates an own property) — §3.5.
6. **Caret indices are char indices, not UTF-16**
   (§3.6) — differs for astral characters.
7. **`select()` / `setSelectionRange` on a
   non-input/textarea throw `TypeError`** (Chrome:
   `InvalidStateError` — error-naming deviation, same
   class as M24).
8. **No `UIEvent`** — `KeyboardEvent` /
   `InputEvent` / `MouseEvent` chain to `Event.prototype`
   directly (recorded since M37).
9. **Enter does NOT submit forms; Tab does NOT traverse
   focus; no IME/composition.** `keypress` only for
   printable chars + Enter. `keyCode` comes from the
   driver's `windowsVirtualKeyCode` — Veyra has no own
   keyboard layout table.
10. **`<fieldset disabled>` + `:scope` / `Node.contains`:**
    still missing (recorded in M37) — the "enabled" check
    inside a disabled fieldset is the only place the
    driver needs them.
11. **`Input.insertText` CDP reply is `{}` either way**
    (Chrome-like); the actor's inserted-bool is not
    exposed.
12. `getModifierState` accepts any modifier name; unknown
    names return `false` (Chrome: `false` for unknown
    names too — no deviation claimed, just noted).

## §7. Parent verification

*(Diisi parent.)* **M38 DONE** — diverifikasi mandiri
2026-11-09 ~04:50 WIB. Semua angka di bawah adalah run
parent sendiri; log di `~/workspace/m38-logs/v-*.txt`
(catatan: restart service di tengah verifikasi menghapus
`/tmp/m38-v-*.txt` — tiga run suite penuh sudah terbaca
sebelumnya dan run per-crate + gate diulang dengan log di
`m38-logs/`).

**Baterai (sekuensial):** default **757/757, exit 0, 0
warning**, 71 baris ok (percobaan pertama, tanpa flake);
real-text (workspace-level `--features real-text`)
**777/777, exit 0**, 2 baris warning = raster.rs:241
pre-existing + summary; no-default **757/757, exit 0**;
paint **35/35** (+ engine-api paint 5/5 dalam run
workspace = 40/40); bidi **28/28**; devtools **87/87**;
stub **9/9**. Suite baru, dijalankan terpisah oleh parent:
keyboard_event 8, focus 11, input_value 8,
computed_style 9 (8 lama + 1 baru), engine-api keyboard
14 — total baru 49, 708+49 = 757 ✓. M11 hash keduanya ok.
Fuzz release **2000/2000, 0 panics** (slowest 6.352 µs
#59 — milik agen 2.373 µs; timing slowest-iteration
bervariasi dengan load, hitungannya yang dinilai).

**Gate 1** (`playwright-keyboard.mjs`): **HIJAU, exit 0,
byte-identik dengan run agen** —
`{"ok":true,"value":"!Efan"}` (fill Elfan/hello/25,
type '!' → "!Elfan", ArrowRight ×2 + Backspace → "!Efan",
Enter down/up tercatat, disabled → "not enabled",
readonly → "not editable", bare button 200×100 di
(0,0)). **Gate 2** (`cdp-input-keyboard.mjs`): **HIJAU,
exit 0, `{"ok":true}`**. **Regresi** dom-mo + stable +
click: **ketiganya HIJAU, exit 0, byte-identik**
(stable: timestamp berbeda seperti biasa — itu waktu,
bukan isi). Tidak ada server nyasar sesudah run.

**Bacaan kode (parent):** UA sheet persis SATU aturan
(computed.rs:88); resolveNode diteruskan
arm (server.rs:1896) → actor (variant `object_id`) →
engine (`dom_resolve_node` → `dom_resolve_target`); urutan
focus/blur (`change` → `focusout` → `blur`) dan rangkaian
`dispatch_key_event` sesuai plan. Klaim agen §3.1
**terverifikasi dari source driver**: `_activelyFocused`
membaca `node.getRootNode().activeElement` DAN
`node.ownerDocument.hasFocus()` — keduanya memang tidak
ada sebelum M38, jadi tambahan itu wajib, bukan scope
creep.

**Dua temuan baru parent (dari bacaan kode, bukan
blocker — keduanya di luar hitungan gate):**
1. **Blur-`change` bisa dobel.** `value_at_focus`
   ditangkap saat fokus dan dibandingkan saat blur tanpa
   peduli BAGAIMANA value berubah. Untuk fill tipe
   setValue (mis. number) driver SUDAH dispatch `change`
   sendiri, lalu blur dispatch `change` kedua (value masih
   beda dari saat fokus). Chrome: value yang di-set
   script TIDAK memicu `change` saat blur sama sekali.
   Gate tidak menghitung change #age, jadi tidak ada
   dampak gate — dicatat sebagai ketidaktepatan kecil.
2. **Backspace/Delete di posisi no-op:** `beforeinput`
   di-dispatch SEBELUM `delete_selection_or_char`
   menemukan tidak ada yang bisa dihapus — jadi Backspace
   di caret 0 memicu `beforeinput` tapi tidak `input`.
   Chrome tidak memicu keduanya. Ketidaktepatan kecil
   yang sama kelasnya.

**Keputusan DONE:** semua kriteria plan §7 terpenuhi
(Gate 1 + Gate 2 + regresi hijau, baterai tidak turun,
fuzz hijau, hash identik). Gap ukuran intrinsik
form-control (§3.3/§6.1) adalah gap engine nyata untuk
milestone tersendiri, bukan kegagalan M38 — gate
mengakalinya fixture-side seperti button di M37.

## §9. Files changed

Source (8 files):

- `crates/veyra-js/src/bindings.rs` — `KeyboardEvent` /
  `InputEvent` protos + constructors, `getRootNode()`,
  focus/blur, value-model accessors/methods,
  `document.activeElement` / `hasFocus()`, focus/input
  helpers, `install_globals` registration, `EventState`
  keyboard/input fields.
- `crates/veyra-js/src/runtime.rs` — `InputState`
  (with internal `anchor` + `default_value` +
  `value_at_focus`), `KeyEventKind`,
  `KeyboardEventInit` / `InputEventInit`,
  `HostState.active_element` / `input_state`,
  `BoaRuntime::insert_text` + `dispatch_key_event` +
  `dispatch_keyboard_event` / `dispatch_input_event` +
  caret helpers (`replace_selection`,
  `delete_selection_or_char`, `move_caret`, `line_start`,
  `line_end`), stub versions of both methods.
- `crates/veyra-js/src/lib.rs` — re-exports
  `KeyEventKind`, `KeyboardEventInit`, `InputEventInit`.
- `crates/veyra-engine-api/src/lib.rs` —
  `Engine::dispatch_key_event` + `Engine::insert_text`,
  re-export of `KeyEventKind`.
- `crates/veyra-engine-api/src/dom.rs` —
  `dom_resolve_node` gains the `object_id` parameter,
  threaded to `dom_resolve_target`.
- `crates/veyra-style/src/computed.rs` — UA sheet + ONE
  rule `button { display: inline-block; }` (after the
  `img` rule).
- `crates/veyra-devtools/src/actor.rs` —
  `EngineCommand::DomResolveNode` gains the `object_id`
  field; new `DispatchKeyEvent` + `InsertText` variants +
  `EngineActor::dispatch_key_event` / `insert_text` +
  handlers; import of `KeyEventKind`.
- `crates/veyra-devtools/src/server.rs` —
  `DOM.resolveNode` arm threads the objectId; new
  `Input.dispatchKeyEvent` + `Input.insertText` arms;
  import of `KeyEventKind`.

Tests (6 files):

- `crates/veyra-js/tests/keyboard_event.rs` (NEW, 8
  tests), `focus.rs` (NEW, 11 tests), `input_value.rs`
  (NEW, 8 tests), `computed_style.rs` (+1 test, fixture
  gained `<button id="bare-btn">`).
- `crates/veyra-engine-api/tests/keyboard.rs` (NEW, 14
  tests).
- `crates/veyra-devtools/tests/integration.rs` (+7
  tests + `keyboard_fixture_html()` / `keyboard_page()`
  / `dispatch_key` / `insert_text` / `keyboard_events`
  helpers).

Gate scripts (2 NEW; the three regression scripts NOT
modified):

- `crates/veyra-devtools/tests/client/
  playwright-keyboard.mjs` (NEW, Gate 1).
- `crates/veyra-devtools/tests/client/
  cdp-input-keyboard.mjs` (NEW, Gate 2).

Docs:

- `docs/KEYBOARD_EVALUATION.md` (this file, NEW).
- `docs/DEVTOOLS_EVALUATION.md` §3.18,
  `docs/ENGINE_DECISIONS.md` §47,
  `docs/ARCHITECTURE.md` §3.42, `docs/ROADMAP.md`,
  `docs/COMPATIBILITY.md`, `docs/JS_EVALUATION.md`
  (updated — see those files).

Logs: `~/workspace/m38-logs/` (raw test output +
gate/regression logs + summary).

NOT touched: `~/MEMORY.md`, `playwright-dom-mo.mjs`,
`playwright-stable.mjs`, `playwright-click.mjs`, M11
hashes, WPT baseline.
