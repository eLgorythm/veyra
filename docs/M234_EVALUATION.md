# M234 Evaluation — navigator + window globals/console/performance

Source: API gap audit M231 tier-1 #7+#8
(`docs/API_GAP_AUDIT_M231.md`). Baseline M233: battery
2108/2130/2108, regressions effective 418/418, TND
104/47 with the known M227 rename, M11 hashes unmoved.

## What was built

New module `crates/veyra-js/src/navigator_window_bindings.rs`
(~2.9k lines) plus wiring in `bindings.rs` (event
target/currentTarget resolution for plain EventTargets,
console augmentation hook, install call, toString tags),
`runtime.rs` (user-activation state, console
counts/group depth, window status, idle callbacks,
performance entries, Web Locks state, tick firing idle
callbacks, trusted-input activation marking, detached
option selectedness), `lib.rs` (module decl), and the
`selected` IDL getter/setter detached-option fix in
`bindings.rs`.

Navigator (window realm; worker navigator deliberately
unchanged):

- `language`/`languages` from `LC_ALL`/`LANG`
  (`id_ID.UTF-8` → `id-ID`, list adds the base `id`);
  no/invalid locale → engine default `en-US`.
- `hardwareConcurrency` real (`available_parallelism`),
  `cookieEnabled=true`, `pdfViewerEnabled=false`,
  `webdriver=false`, `doNotTrack=null`,
  `javaEnabled()=false`, `vibrate()=false` for any
  pattern (missing argument is a TypeError — there is
  no vibrator).
- Legacy identity constants: `appCodeName="Mozilla"`,
  `appName="Netscape"`, `product="Gecko"`,
  `productSub="20030107"`, `vendor=""`, `vendorSub=""`,
  `appVersion=""` (the UA does not start with
  `Mozilla/5.0 (` — the M172 worker rule).
- `plugins`/`mimeTypes`: honest empty lists
  (`length=0`, `item`/`namedItem` → null,
  `plugins.refresh()` no-op).
- `sendBeacon`: real POST through the existing sync
  fetch hook; invalid/non-http(s) URL, body over
  64 KiB, missing hook, or a cross-origin non-simple
  content type (refused instead of bypassing CORS)
  → `false`.
- `userActivation`: real trusted-input marking
  (mousedown/click/pointerdown, touchstart/touchend,
  keydown); `hasBeenActive` persistent per document,
  `isActive` within 5 s.
- `connection`: `effectiveType="4g"`, `saveData=false`;
  downlink/rtt are documented unmeasured defaults
  (online 10/50, offline 0/0); `onchange` stored.
- `storage.estimate()`: local+session web-storage bytes
  for the origin against the real 5 MiB store cap;
  `persist()`/`persisted()` resolve `false`.
- `permissions.query()`: clipboard-read/write reflect
  automation grants (`granted`) else `prompt`;
  notifications/geolocation/camera/microphone/
  persistent-storage/screen-wake-lock/midi/
  background-sync/sensors/payment-handler → `denied`;
  unknown name rejects TypeError. Result is an
  EventTarget-shaped `PermissionStatus`.
- Web Locks (`navigator.locks.request`/`query`):
  per-realm exclusive/shared, FIFO queue,
  `ifAvailable` callback with `null`, callback may
  return a thenable (lock held until it settles),
  reserved `-` names and `steal` reject
  `NotSupportedError`.

Window:

- `self === window`, `screen` (= viewport, there is one
  screen) + `screen.orientation` (type from aspect,
  angle 0, `lock()` rejects `NotSupportedError`),
  `origin` (serialized origin or `"null"`),
  `outerWidth/Height` = inner, `screenX/Y/Left/Top=0`,
  `visualViewport` (viewport size, scale 1, offsets 0,
  pageLeft/pageTop = document scroll),
  `crossOriginIsolated=false`, legacy `status`
  read/write.
- `alert`/`confirm`/`prompt`/`print`: no dialog UI and
  no automation dialog interception exists, so dialogs
  are immediately dismissed (headless auto-dismiss:
  `confirm` → `false`, `prompt` → `null`).
- `requestIdleCallback`/`cancelIdleCallback`: fires at
  the next engine tick in registration order;
  `IdleDeadline.timeRemaining()` capped at 50 ms,
  `didTimeout` from the timeout option.
- `EventTarget` constructor: real add/remove/dispatch,
  `handleEvent` objects, once/passive/capture parsing,
  target/currentTarget/composedPath resolution.
- `Image(width,height)`, `Audio(src)` (preload="auto"),
  `Option(text,value,defaultSelected,selected)` create
  real elements on the existing HTML*Element
  prototypes; plain calls throw TypeError. Detached
  option selectedness now works (own state, defaulting
  to the `selected` attribute).
- `DOMMatrix`/`DOMPoint`: real math — identity,
  sequence 6/16 (column-major), dict init, string
  forms `matrix/matrix3d/translate/translateX/
  translateY/scale/scaleX/scaleY/rotate`
  (single-function), a–f/m11–m44 get/set,
  `is2D`/`isIdentity`, multiply/translate/scale/
  rotate/inverse/transformPoint/toFloat32Array/
  toFloat64Array/toString/toJSON/fromMatrix/
  fromFloat32Array/fromFloat64Array; non-invertible
  inverse is the NaN matrix. DOMPoint x/y/z/w,
  matrixTransform, toJSON, fromPoint.

Console batch (window + worker, shared `build_console`):
`trace`, `dir`, `dirxml`, `table`, `group`,
`groupCollapsed`, `groupEnd` (indentation by depth),
`count`, `countReset`, `assert` (false → error-level
"Assertion failed"), `clear`.

Performance: `mark` (options startTime/detail),
`measure` (mark names or options dict; missing mark
throws SyntaxError), `getEntries`, `getEntriesByType`,
`getEntriesByName`, `clearMarks`, `clearMeasures`,
`clearResourceTimings`, synthesized navigation entry
(name = document URL, type `navigate`, start 0) and
legacy `performance.navigation`.

Absent-stay-absent (feature detection gets `undefined`,
never a fake): `share`/`canShare`, `getBattery`,
`geolocation`, `mediaDevices`, `serviceWorker`,
`bluetooth`/`usb`/`serial`/`hid`/`xr`/`gpu`,
`wakeLock`, `credentials`, `keyboard`, `getGamepads`,
`requestMIDIAccess`, `DOMMatrixReadOnly`/
`DOMPointReadOnly`.

## Gate

`playwright-navigator-window.mjs` (CDP) +
`puppeteer-navigator-window-bidi.mjs` (BiDi), 8 checks
each: navigator identity/language/hardware + absent
pin, sendBeacon real POST (server-verified body) +
vibrate/activation/connection, storage/permissions/
locks (ordering + ifAvailable + query), window
globals/screen/dialog auto-dismiss, requestIdleCallback
+ cancel, EventTarget/Image/Audio/Option ctors,
DOMMatrix/DOMPoint math, console batch + performance
entries. **8/8 + 8/8; negative control vs M233 binary
0/8 both paths.**

Two bugs found and fixed during gate bring-up:
`lock_can_grant` rejected the queue front itself (locks
never granted — candidate-aware grant check now), and
detached `Option.selected` always read `false`
(selectedness state added).

## Suites

Builder resumed after a compaction timeout (work intact;
battery driver still alive, resumed in place — no green
phase rerun). Logs `~/workspace/m234-logs/`.

- Gate **8/8 CDP + 8/8 BiDi**, negctl M233 **0/8** both
  (re-run green after the leak fix below; final sha
  debug `91464b07`, release `a71eeffd`).
- Battery raw: default **2109/3**, realtext **2130/4**,
  nodefault **2109/3** (+4 new unit tests vs M233's
  2108/2130/2108). The 3 shared failures: two pins
  asserting `alert === undefined` (updated — M234 adds
  auto-dismiss dialogs; green isolated) and
  `old_root_released_after_navigation`, a real M234
  regression: the EventTarget (and DOMPoint) constructor
  closure captured the prototype `JsObject`, violating
  `make_native`'s plain-data-capture SAFETY invariant —
  the untraced capture rooted the ctor<->proto cycle and
  the dead realm's document wrapper with it. Fixed by
  fetching the proto from refs per construction (and
  dropping DOMPoint's unused capture); test green
  isolated x3 after fix. Realtext's 4th failure was the
  `microbenchmark_split_sane` timing flake, green
  isolated. Effective battery **2112/2134/2112** by
  isolated reruns (parent to confirm with own battery).
- Stub **89/0**, TND **104/47** identity = canonical
  except the known M227 rename, fuzz **2000/0**,
  M11 style+geometry hashes unmoved.
- Regressions raw **415/420**; antre3a (font render),
  early-dcl, and puppeteer-first-use green on isolated
  rerun; both modern-probes timed out on Wikipedia.
  Effective **418/420**.
- Raw **17/17**, Gate3 **23/23**, jscompat **149+149+6**.

## Honest remainders

- Dialogs: Playwright/Puppeteer `page.on('dialog')`
  does not fire; no dialog UI or interception yet.
- `connection` downlink/rtt/effectiveType are
  unmeasured defaults; offline toggle does not notify
  `connection.onchange` yet.
- `storage.estimate` does not count IndexedDB/cache
  usage.
- Web Locks are per-realm (no cross-tab locking);
  `signal` option not implemented.
- `sendBeacon` credentials mode is SameOrigin
  (spec says include); cross-origin non-simple
  content types are refused rather than CORS-preflighted.
- `screen` is the viewport; orientation angle always 0.
- `requestIdleCallback` fires at the next tick, not at
  a measured idle point.
- DOMMatrix string parsing is single-function only
  (no `translate(...) rotate(...)` chains, no
  skewX/skewY); `toFloat32Array`/`toFloat64Array`
  return plain Arrays, not typed arrays.
- Console `trace` has no real stack; `profile`/
  `profileEnd`/`memory`/`timeStamp` absent.
- Performance: no resource entries are recorded
  (`clearResourceTimings` is a no-op); navigation entry
  duration is time-since-origin, redirectCount 0
  (untracked); no legacy `performance.timing`.
- Worker navigator unchanged (language/languages still
  absent there — existing pin); console batch does
  apply to workers.
- Detached option selectedness is not carried into a
  select's state when the option is later inserted
  (select defaults still come from attributes).

## §7 Parent verdict

(parent fills after independent verification)

## §7 Parent verdict (2026-12-23)
DONE parent-verified. Sha 91464b07; gate 8/8+8/8; battery full 2112/0
(confirms builder effective tally). Negctl 0/8 regressions effective
418/420. Leak fix in EventTarget/DOMPoint ctor captures verified by
full battery.
