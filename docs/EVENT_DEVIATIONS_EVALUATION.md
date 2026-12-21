# Event Deviations Evaluation (M187)

## §1 Finding
Testing re-run 7 + research 2026-12-11: eventPhase/constants
absent, stopImmediatePropagation absent, stopPropagation breaks
same-object listeners (spec violation), passive preventDefault
applies, composedPath empty for window/non-node targets,
isTrusted/timeStamp absent.

## §2 Scope
DOM Standard event dispatch semantics for the above; twin gates
both drivers; negctl vs M186.

## §3 Implementation
- `EventState` (bindings.rs) gains `immediate_propagation_stopped`,
  `event_phase`, `is_trusted`, `time_stamp`, `passive_depth`,
  `composed_path_target`. `stopImmediatePropagation` sets both
  flags; every listener loop (node, window, merged-main node +
  window, XHR, XHR upload, WebSocket, AbortSignal, FileReader,
  Worker object, IndexedDB, Rust `veyra-dom::invoke_listeners`)
  breaks only on the immediate flag, so `stopPropagation` lets
  remaining same-object listeners run (incl. merged-main and
  Rust listeners on the same node); between objects/phases the
  walk still stops on `propagation_stopped` (incl. the window
  bubble guard). Stop flags clear at dispatch start
  (re-dispatch clean).
- `eventPhase` set per phase (capture 1 / target 2 / bubble 3,
  window capture 1, window target 2, non-node target 2), reset
  to 0 in `finish`/end-of-dispatch. Constants NONE/
  CAPTURING_PHASE/AT_TARGET/BUBBLING_PHASE on Event.prototype
  and the Event constructor.
- Passive: `call_listener_callback` marks `passive_depth` for
  the listener duration; `preventDefault` (and
  `returnValue=false`) is a no-op while depth > 0.
- `composedPath`: window target -> [window]; non-node targets
  (XHR/WS/AbortSignal/FileReader/Worker/upload via id fields,
  IndexedDB via `composed_path_target`) -> [target]. Root
  cause of plain-tree []: `dispatch_js_event` (click()/focus/
  input fresh-event path) never set `dispatching`, which
  composedPath gates on — now set (dashboard issue 141).
- `isTrusted`: false for script-constructed (even when script
  dispatches), true on UA paths (dispatch_js_event, mouse/
  keyboard/touch, popstate/hashchange/load/DCL/readystatechange/
  page-transition, error/reportError, form submit, XHR/WS/
  abort/FileReader/Worker/IDB fresh events, worker message).
- `timeStamp`: ms since a process origin captured at first
  event construction (monotonic, >= 0).
- Legacy: `srcElement` alias of target, `cancelBubble`
  get/set, `returnValue` get/set.
- T-13 pins flipped to spec in event-propagation twins
  (composedPath path, passive ignored, stopImmediate stops,
  eventPhase 1/2/3); matrix row updated.

## §4 Gate
Twin gates `playwright-event-deviations.mjs` (CDP) +
`puppeteer-event-deviations-bidi.mjs` (BiDi), 14 checks
(12 discriminating + nd1/nd2): eventPhase+constants,
stopPropagation same-object, stopImmediate, passive no-op,
composedPath window, composedPath AbortSignal, isTrusted,
timeStamp, legacy trio, capture stopPropagation, re-dispatch,
window stopPropagation. Gate 14/14 both drivers; negctl vs
M186 binary 2/14 both (only nd1/nd2 pass).

## §5 Verification
Builder 11-phase driver `~/workspace/m187-logs/` ALL PHASES
DONE: build sha-reproduced (debug `e1b3b73a…`, release
`2ee8b01f…`), gate 14/14 both, negctl 2/14 both vs M186,
gates-prev green, battery clean 1963/1983/1963/83, TND
104/47 failed set identical, M11 unchanged, regressions
305/305 (303 + 2 new gates; first run pass=305 fail=0 but
phase FAILED on stale `pass=303` grep — driver fixed, rerun
green), raw 17/17, Gate3 23/23, jscompat green both + 6/6,
lib green, CDP 93/16, matrix 205/99. Driver died once
mid-battery (VM restart), resumed by phase markers.

## §6 Deviations
- `timeStamp` origin is first-event-construction, not the
  realm performance time origin (close, monotonic; not
  spec-exact relative to `performance.now()`).
- IndexedDB listener registration does not store `passive`
  (tuple listeners), so passive preventDefault is not
  enforced for IDB listeners; phase/trusted/composedPath/
  stopImmediate are.
- Phase constants on subclass constructors (CustomEvent etc.)
  not installed; instances inherit via Event.prototype.
- `cancelBubble=false` / `returnValue=true` setters are
  no-ops (spec legacy behavior).

## §7 Parent verdict
PASS (2026-12-11). Parent verification independent in
`~/workspace/m187-logs-v/`: gate 14/14 both drivers, negctl
2/14 both vs M186, gates-prev green, battery clean, TND
104/47 failed set identical, regressions 305/305, raw 17/17,
Gate3 23/23, jscompat green, CDP 93/16, matrix 205/99, both
shas reproduced. Regression phase restarted repeatedly
(driver deaths, VM restarts); parent added per-script timeout
240s (modern-probe 900s after two probe kills adjudicated as
timeout artifacts, log mid-list) — first clean parent run
303/305, rerun 305/305. Adjudications: builder numbers stand;
deviations in §6 accepted as follow-ups; dashboard issues
141 (composedPath root cause), 142/143 (driver deaths, spin).
