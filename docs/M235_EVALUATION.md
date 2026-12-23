# M235 Evaluation — event constructors + MouseEvent modifiers

Source: audit M231 tier-1 #9. Baseline M234 battery
2112/2134/2112, regressions 418/420, TND 104/47 (known
M227 rename delta), M11 unmoved.

## Before
`PointerEvent`, `WheelEvent`, `FocusEvent`, `DragEvent`,
`ClipboardEvent`, `CompositionEvent`, `UIEvent`,
`HashChangeEvent`, `PopStateEvent`, `StorageEvent`,
`CloseEvent`, `AnimationEvent`, `TransitionEvent`,
`BeforeUnloadEvent`, `SubmitEvent`, `FormDataEvent`,
`ToggleEvent` absent — synthesizing one was a TypeError.
`MouseEvent` had no modifier keys, `getModifierState`,
`movementX/Y`, `offsetX/Y`, `pageX/Y`, `x/y`, `which`;
CDP `Input.dispatchMouseEvent` modifiers were parsed and
dropped, BiDi held keyboard modifiers never rode pointer
actions. `onpointer*`/`ontouch*`/`onanimation*`/
`ontransition*`/`onfullscreen*`/`onvisibilitychange`
handler properties absent.

## Built
- `crates/veyra-js/src/event_ctors.rs` (new): table-driven
  constructors with init dicts and spec inheritance
  (Pointer/Wheel/Drag → MouseEvent → UIEvent → Event;
  Focus/Composition → UIEvent; rest → Event).
  Mouse-family fills shared mouse fields; UI family fills
  `detail`/`view`. Wheel delta constants on ctor + proto;
  Pointer `getCoalescedEvents`/`getPredictedEvents` → `[]`.
- Mouse/Keyboard/Input/Touch protos reparented to
  `UIEvent.prototype` (`instanceof UIEvent`, `view`,
  derived `which`).
- `MouseEvent`: ctrl/shift/alt/meta, `getModifierState`,
  `movementX/Y`, `offsetX/Y` (init value, else target
  border-box derivation via layout hook, else client),
  `pageX/Y` (init, else client + document scroll), `x/y`.
- Host path: CDP modifiers mask and BiDi held modifiers
  thread through actor/engine into the dispatched event;
  engine tracks last mouse position for movement deltas.
- `EVENT_HANDLER_NAMES` 94 → 118 (+pointer/touch/
  animation/transition/fullscreen/visibility); both
  event-handler pins updated.
- Unit tests `crates/veyra-js/tests/event_ctors.rs` (+4);
  gates `playwright-event-ctors.mjs` /
  `puppeteer-event-ctors-bidi.mjs` (8 checks each,
  check 7 = host Shift+mouse + movement over the wire).

## Suites (builder, logs `~/workspace/m235-logs/`)
- Gate 8/8 CDP + 8/8 BiDi; negctl vs M234 binary 0/8
  both paths.
- Battery default 2115/1 raw — the one failure was the
  `websocket.rs` pin asserting `CloseEvent` absent; pin
  corrected to the new spec behavior, isolated rerun
  9/0, and realtext/nodefault (run after the fix) green:
  effective **2116/0** (= 2112 + 4 new unit tests).
- realtext 2138/0, nodefault 2116/0, stub 89/0.
- TND 104/47, failed set = canonical 47 with only the
  known M227 rename delta.
- Fuzz 2000 seed 42: 0 panics. M11 style+geometry ok.
- Regressions **421/422** — only
  `playwright-modern-probe.mjs` (CDP Wikipedia timeout,
  usual); BiDi modern-probe passed this run. Both new
  gate scripts and both updated event-handler pins pass
  inside the regression set.
- Raw 17/17, Gate3 23/23, jscompat 149+149+6.
- Binary sha256 debug `fb264462…`, release `6e43198a…`
  (debug relinked by battery feature cycles, rebuilt
  byte-identical before jscompat).
- Two VM restarts killed the suite driver mid-battery
  and mid-regressions; resumed per-phase/per-script
  (`.exit` markers), no green work rerun.

## Remainders
- `getCoalescedEvents`/`getPredictedEvents` always `[]`
  (no coalescing queue; engine dispatches no pointer
  events of its own yet — pointerdown etc. are not
  host-dispatched, only constructible/dispatchable).
- `DragEvent.dataTransfer` / `ClipboardEvent.clipboardData`
  default `null` (Chrome ctor default); no host drag/paste
  dispatch carries one yet.
- `offsetX/Y` derivation uses the border box (padding
  edge differs by border width — same tier as
  `clientWidth`).
- `StorageEvent.storageArea` is init passthrough, no
  identity validation; `BeforeUnloadEvent.returnValue`
  writable own prop, no prompt semantics.
- Worker realm does not get the new constructors
  (window-only install, like MouseEvent before it).
- `visibilitychange` handler installed on all targets
  per the M101 table deviation (spec: Document-only).

## §7 Parent verdict
(parent)

## §7 Parent verdict (2026-12-24)
DONE parent-verified. Sha fb264462; gate 8/8+8/8; battery 2116/0.
Negctl 0/8 regressions 421/422. Remainders: engine does not dispatch
pointer events itself yet, coalesced/predicted empty, worker realm
no new ctors.
