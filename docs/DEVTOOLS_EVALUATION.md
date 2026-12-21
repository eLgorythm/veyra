# Veyra DevTools — CDP Server Evaluation (M21)

Status: DONE (2026-11-08). Phase 6's first milestone: a real,
working CDP server. Playwright `connectOverCDP` drives it
end to end (new page, goto, evaluate); screenshot is proven
by a raw-CDP `Page.captureScreenshot` + pixel check.

## 1. Design

### 1.1 Crate layout

New crate `veyra-devtools` (`crates/veyra-devtools/`):

- `src/protocol.rs` — hand-written `serde` protocol types:
  `CdpRequest` (id kept as raw `Value`, echoed verbatim),
  `CdpResponse` / `CdpEvent`, error codes (parse -32700,
  invalid request -32600, method not found -32601, invalid
  params -32602), `PROTOCOL_VERSION = "1.3"`,
  `TargetInfo` (CDP shape, no `webSocketDebuggerUrl`,
  optional `browserContextId`), `ListEntry` (`/json/list`
  shape, with `webSocketDebuggerUrl`, no
  `devtoolsFrontendUrl` — no frontend is shipped),
  `VersionInfo` (no V8/WebKit keys, no `jsVersion`, no
  `revision`), `js_value_to_remote_object`,
  `json_to_js_value`, `js_error_to_exception_details`
  (parses Boa `(unknown at:LINE:COL)` into 0-based
  line/column, else (0,0); `exceptionId` from a
  process-wide counter; `text: "Uncaught"`),
  `console_level_to_cdp`.
- `src/actor.rs` — `EngineActor`: the engine thread + mpsc
  + oneshot command channel. See §1.2.
- `src/server.rs` — tokio HTTP + WebSocket server, dispatch,
  session routing, broadcast events. See §1.3.
- `tests/client/` — Node integration tests (own
  `package.json`, `private: true`; `node_modules/` is NOT
  committed and NOT part of any deliverable):
  `playwright-test.mjs` (the sole Fase 3 client gate),
  `capture-playwright.mjs` + `capture-puppeteer.mjs` (Fase 0
  handshake capture tools), `latency-bench.mjs`.
- `tests/integration.rs` — Rust integration tests (12):
  protocol surface over a raw WebSocket client, plus the
  Playwright Node flow and a raw-CDP screenshot-content
  test.

### 1.2 Threading: the engine never moves

`Engine` is `!Send` (`Rc<RefCell>` DOM, `&mut self`
everywhere) and its network path uses `block_on` per
fetch. So the engine lives on ONE dedicated OS thread
("engine thread") and never moves. The tokio server sends
commands over `std::sync::mpsc` and awaits replies via
`tokio::sync::oneshot`. Commands execute SERIALLY on the
engine thread. One command at a time; concurrent clients
queue — they do not race.

The actor starts with `load_html("about:blank", "")`, so
the server always has one blank page target (tab 1) and
`page.evaluate` works on the blank page (the runtime is
created by `load_html`). `EngineActor::start` blocks until
the engine thread reports its id (mpsc handshake); the
F0d test `ping_runs_on_the_engine_thread` proves an Engine
method runs on the engine thread and its result returns.

### 1.3 Transport

- One `TcpListener` on `127.0.0.1` (port 0 = ephemeral)
  serves both HTTP and WebSocket: the request head decides.
  HTTP is a small hand-rolled HTTP/1.1 responder on tokio
  (two GET endpoints only — no `hyper` server, no
  `reqwest`); the WebSocket handshake is done by
  tungstenite (`create_response` + `WebSocketStream::
  from_raw_socket`), never by hand-rolled header math.
  Base64 is hand-rolled per workspace convention
  (`encode_base64`, promoted from the test-only helper in
  veyra-resource — no new `base64` crate).
- `GET /json/version`: `Browser` = `Veyra/{version}`
  (from `Engine::version()`), `Protocol-Version` = `1.3`,
  `User-Agent` = Config user agent,
  `webSocketDebuggerUrl` = the real browser WS URL.
  `V8-Version` and `WebKit-Version` are OMITTED — Veyra
  has no V8/WebKit; fabricating versions would be a lie.
  Both real clients tolerate the omission (proven by
  connecting in Fase 3).
- `GET /json/list`: one entry per real target from
  `CoreBrowser::tab_ids()` (+ the browser target), each
  with real `id`, `type` (`page` / `browser`), `title`
  (real `document_title`), `url` (real tab URL),
  `webSocketDebuggerUrl` (real, per target). A single
  trailing `/` is stripped from the path first
  (Playwright requests `/json/version/`).
- WebSocket: `/devtools/browser/{id}` (browser session)
  and `/devtools/page/{id}` (page sessions). JSON-RPC
  dispatch: `id` + `method` + `params` in, `id` +
  `result` / `error` out. Unknown method → `-32601
  Method not found`. Malformed JSON → parse error
  (-32700) and the connection STAYS UP (tested).
- Sessions: `Target.attachToTarget` returns `sessionId`
  (`veyra-{counter:08x}`, process-wide counter);
  messages carrying `sessionId` route to that target's
  session; unknown `sessionId` → error. Flat mode
  (`Target.setAutoAttach`) routes without `sessionId`.
  Execution context ids come from a global AtomicU32
  starting at 1. A page connection immediately sends
  `Runtime.executionContextCreated` (the context exists
  from session establishment).

### 1.4 Enabling work in the engine (part of M21)

- `Engine::evaluate_js(source) -> Result<JsValue, JsError>`
  and `Engine::evaluate_js_awaited(source)` (for CDP
  `awaitPromise: true`; drains microtask jobs up to 10
  rounds, else an honest "promise did not settle after
  draining jobs" error — a timer/fetch-dependent promise
  cannot settle during evaluate, and the engine is
  synchronous with no Boa interrupt, so it errors
  instead of hanging). Neither changes `run_scripts`
  behaviour (hash tests stay green).
- `Engine::call_function_on(function_source, this_object,
  args, await_promise)` — the log demanded
  `Runtime.callFunctionOn`; implemented in veyra-js
  (`CallArgument` enum: `Value` / `ObjectId` / `Json` —
  composite `{value}` arguments are materialized in the
  page as a parenthesized literal, so the structure
  reaches the page exactly).
- `Engine::add_init_script(source) -> String` /
  `remove_init_script(identifier) -> bool` — init scripts
  run FIRST (prepended as classic, non-defer, non-async
  entries with `url: "init-script:{id}"`); empty by
  default, so M7/M10 hashes are unchanged.
- `Engine::set_color_scheme` / `set_reduced_motion` —
  the media evaluator now answers `prefers-color-scheme`
  and `prefers-reduced-motion` for real (see §3.2).
- `Engine::viewport()` — current viewport; screenshots
  capture it.

## 2. Fase 0 handshake log (the evidence)

Fase 0 built a stub WS server that logged every CDP
method the real clients sent (and answered -32601 to
all). The log DEFINES the minimum method set — the
plan's domain list was the floor, the log is the
authority. Progressive capture: each method got a
minimal honest answer only when the log proved the
client needed it, then the capture re-ran to the next
wall (a pure -32601 stub only ever reveals the FIRST
method each client sends).

### 2.1 puppeteer-core 25.16.0

Pinned in Fase 0; **removed as a test target by El's
decision 2026-11-08 03:33 WIB** (Playwright is
dominant). The test file and the dependency are gone;
this log is RETAINED as evidence — it is what proved
`Target.setAutoAttach` is used by real clients, which
put flat mode in M21's scope. The capture script
(`tests/client/capture-puppeteer.mjs`) is retained for
reference; it can no longer run (puppeteer-core is not
installed).

Method order during connect + newPage + goto + evaluate
+ screenshot (raw log order):

1. `Target.getBrowserContexts` — puppeteer's FIRST
   method; `connect()` throws without it. Returns
   `{"browserContextIds": ["default"]}` — Veyra has
   exactly one browser context, the default.
2. `Target.setDiscoverTargets` — next wall. Sets the
   connection's `discover` flag.
3. `Target.setAutoAttach` — **flat mode confirmed**.
   Puppeteer sends `waitForDebuggerOnStart: true`. The
   flag is ACCEPTED but the target is never actually
   paused — Veyra has no debugger pause; scripts run
   synchronously at load and the target is running from
   the moment it is attached.
   `Runtime.runIfWaitingForDebugger` returns `{}` vacuously
   (its postcondition "the target is running" holds).
   Refusing would break every puppeteer connect; claiming
   a pause while not pausing would be the lie.
   `flatten` is accepted either way: sessions always
   route with `sessionId` on the browser connection
   (flatten:true semantics), and a flatten:false client
   can also use the per-target WS (`/devtools/page/{id}`).
   Sent 3× during connect + newPage + close. Bug found
   & fixed: the first implementation attached a NEW
   session to the blank tab on every call (duplicate
   sessions for one target). Now idempotent per target
   per connection.
4. `Target.createTarget` (newPage) — returns
   `{"targetId"}`; puppeteer's `newPage` waits for the
   `attachedToTarget` event for the new tab.
5. `Network.enable` → `Page.enable` →
   `Page.getFrameTree` → `Page.setLifecycleEventsEnabled`
   → `Runtime.enable` → `Audits.enable` →
   `Performance.enable` → `Log.enable` →
   `WebMCP.enable` — the plan listed the `*.enable`
   calls as -32601, but the log requires them to
   SUCCEED: they are accepted with `{}` (registering
   interest) and M21 emits NO events for those domains.
   No data is fabricated. Same for the matching
   `*.disable` calls.
6. `Page.addScriptToEvaluateOnNewDocument` — the plan
   listed it as a follow-up, but the log requires it.
   Implemented for real (see §1.4). The injected
   script puppeteer registers during newPage is just
   `//# sourceURL=pptr:internal` (an empty placeholder).
   `worldName` is accepted and ignored — Veyra has no
   isolated worlds; the script always runs in the main
   world (documented deviation).
7. `Page.createIsolatedWorld` — Veyra has ONE JS
   context per document, NO isolated worlds. The arm
   returns the MAIN world's context id (evaluations in
   it run and return correct results, but they are NOT
   isolated — a script there sees the main world's
   globals; documented deviation, real isolated worlds
   = follow-up). It also emits a
   `Runtime.executionContextCreated` event AFTER the
   response — the client keys the utility world on that
   event's `name`.
8. `Emulation.setDeviceMetricsOverride` — the plan's
   predicted caveat. Implemented as an honest mapping
   to `Engine::resize`: `width`/`height` required;
   `width == 0 || height == 0` clears the override
   (resize to 800×600, the engine default);
   `deviceScaleFactor` must be 1 or absent (else
   -32602 — the engine rasterizes at 1×);
   `mobile: true` → -32602 (no mobile emulation);
   screen-geometry extras accepted and ignored (the
   engine has no screen, only a viewport).
   `Emulation.setTouchEmulationEnabled`: `enabled:
   false` → `{}` (vacuously true — no touch input
   exists); `enabled: true` → -32602.
9. `Page.navigate` → `Runtime.evaluate` ×2 →
   `Page.captureScreenshot` → `Browser.close`.

Full flow GREEN: `[ok] connect` → `[ok] newPage` →
`[ok] goto: null` (goto returns null — no Network
events, so no response object; the goto itself
succeeded) → `[ok] evaluate 1+1: 2` → `[ok] evaluate
title: "Veyra CDP Fixture"` → `[ok] screenshot: "png
12370 bytes"` → `[ok] close: undefined`. (This flow
was verified in Fase 0/2; the puppeteer test was
removed by the 03:33 WIB scope change — Playwright
is the Fase 3 gate now, §4.)

### 2.2 playwright-core 1.65.0

The sole Fase 3 client gate (El's decision 2026-11-08
03:33 WIB). Walls found in order, with the fixes:

1. **`/json/version/` 404.** Playwright requests the
   trailing slash. Fix: strip a single trailing `/`
   from the path before matching.
2. **`Browser.setDownloadBehavior`.** Accepted with
   `{}` — Veyra has NO downloads at all, so the setting
   is inert: no download can ever start, whatever the
   behavior. Real download support is a follow-up.
3. **`Target.getTargetInfo` with NO `targetId`.**
   Playwright calls `session.send("Target.getTargetInfo")`
   with no params (its persistent connect path).
   Chrome's behaviour, matched: a missing `targetId`
   means "the target this session is attached to".
4. **Targets without `browserContextId` are detached.**
   Playwright detaches any target whose `targetInfo`
   lacks `browserContextId`. Fix: `TargetInfo` gained
   `browser_context_id` (`"browserContextId"`); page
   targets set `Some("default")` (the one context — the
   same id `Target.getBrowserContexts` returns); the
   browser target has `None`.
5. **`createTarget` response raced `attachedToTarget`.**
   Playwright's `doCreateNewPage` reads the new page
   synchronously after the `createTarget` response —
   Chrome sends the event BEFORE the response. Fix:
   after a successful `Target.createTarget` dispatch,
   the server drains pending broadcast events
   (non-blocking) and PREPENDS them before the response.
   Only `createTarget` gets this treatment; other
   commands' events stay after their response.
6. **Frame id ≠ target id.** Playwright keys the main
   frame's session by the frame id from
   `Page.getFrameTree`. Chrome invariant, matched: the
   main frame's `frame.id` EQUALS its target id.
   (Previously `frame-{target_id}` → "Frame has been
   detached.")
7. `Emulation.setFocusEmulationEnabled` — any value
   accepted with `{}` (Veyra has no focus model; a
   single page is always the focused one).
   `Emulation.setEmulatedMedia` — see §3.2.
   `Inspector.enable` / `disable` — accept-only `{}`.
8. **Utility-world `executionContextCreated` never
   reached the page session (flat-mode routing bug).**
   Playwright keys the utility world on the event's
   `name` and `utilityContext()` waits for it with NO
   timeout. The server sent the event as a dispatch
   extra WITHOUT `sessionId`, so Playwright could not
   route it to the page session. Fix: extra event texts
   get `sessionId` injected when the request carried one.
9. **Navigation replaces the world's contexts; the
   server never re-emitted them.** After `goto`,
   Playwright waits forever for a fresh utility-world
   `executionContextCreated`. Fix: new broadcast
   `TargetEvent::ContextsRecreated`, sent by the actor
   after `InfoChanged`, before `LoadFired` — per
   session: `executionContextDestroyed` (old id) →
   `executionContextCreated` main → one per recorded
   world. The context id is UNCHANGED across navigations
   (same session id); the CONTENT behind it is the new
   document's global — documented.
10. **`Runtime.callFunctionOn` returned -32601.**
    Playwright rewrites ANY protocol error from
    `callFunctionOn` into "Execution context was
    destroyed, most likely because of a navigation."
    Implemented for real (see §1.4): function source
    parenthesized (`({source})`), `this` + args resolved
    via the runtime's object refs, `JsObject::call`.
    Object ids were already real: `boa_to_host` stores
    every object in `__veyra_refs` under `__obj_{id}`.

Full flow GREEN: `[ok] connectOverCDP` → `[ok] newPage`
→ `[ok] goto: null` → `[ok] evaluate 1+1: 2` →
`[ok] evaluate title: "Veyra CDP Fixture"` → `[ok]
close: undefined`, NODE EXIT 0, ~3.6s. Playwright's
`browser.close()` on a `connectOverCDP` browser only
disconnects — it does NOT shut the server down (the
server is not owned by the client). That is correct,
not a bug; puppeteer's `browser.close()` DOES send
`Browser.close`.

## 3. Method coverage

### 3.1 Implemented

| Domain | Methods |
|---|---|
| Browser | `getVersion`, `getTargets`, `close` (graceful server shutdown — response sent BEFORE the listener stops and connections close; the engine thread exits when the last actor clone drops) |
| Target | `getBrowserContexts`, `getTargets`, `getTargetInfo` (incl. no-`targetId` = this session's target), `createTarget`, `attachToTarget`, `detachFromTarget`, `closeTarget`, `setDiscoverTargets`, `setAutoAttach` (flat mode; `waitForDebuggerOnStart` accepted, never paused) |
| Page | `enable`, `disable`, `navigate`, `reload`, `captureScreenshot` (PNG only), `getFrameTree` (ONE frame — the engine has no separate frame documents; iframes are elements), `bringToFront`, `setLifecycleEventsEnabled`, `addScriptToEvaluateOnNewDocument`, `removeScriptToEvaluateOnNewDocument`, `createIsolatedWorld` (returns the main world's context id — NOT isolated, see §2.1.7) |
| Runtime | `enable`, `disable`, `evaluate`, `callFunctionOn`, `runIfWaitingForDebugger` (vacuous `{}`) |
| Network / Log / Audits / Performance / WebMCP | `enable` / `disable` only — accept-only `{}`; M21 emits NO events for these domains |
| Emulation | `setDeviceMetricsOverride` (honest `Engine::resize` mapping), `clearDeviceMetricsOverride`, `setTouchEmulationEnabled` (`false` only), `setFocusEmulationEnabled` (accept-only), `setEmulatedMedia` (real for `prefers-color-scheme` + `prefers-reduced-motion`; `forced-colors` / `prefers-contrast` vacuous-off only) |
| Inspector | `enable` / `disable` — accept-only `{}` |
| Browser | `setDownloadBehavior` — accept-only, inert (no downloads exist) |

### 3.2 `Emulation.setEmulatedMedia` — real media-query support

Playwright's `_updateEmulateMedia` sends all four
features every time (`prefers-color-scheme`,
`prefers-reduced-motion`, `forced-colors`,
`prefers-contrast`; empty value `""` = "no override").
The first version errored on any non-empty feature list
and `newPage` died on it. Two features are now
implemented FOR REAL in the media evaluator
(`crates/veyra-css/src/media.rs`):

- `ColorScheme { Light, Dark }` (default Light) and
  `ReducedMotion { NoPreference, Reduce }` (default
  NoPreference); `Viewport` gained both fields +
  builders; `eval_feature` answers `prefers-color-scheme`
  (light/dark) and `prefers-reduced-motion` (reduce /
  no-preference); unknown values fail closed (false).
- Engine fields `color_scheme` / `reduced_motion` +
  `Engine::set_color_scheme` / `set_reduced_motion`
  (no-op when unchanged, else re-apply viewport +
  `mark_style_dirty()`); `apply_viewport` carries both
  emulated values (incl. the external-stylesheet media
  check). Actor commands `SetColorScheme` /
  `SetReducedMotion`.
- `forced-colors`: `""` / `"none"` → skip (vacuously
  true — the engine renders author colors, no forcing
  exists); `"active"` → -32602. `prefers-contrast`:
  `""` / `"no-preference"` → skip (vacuously true);
  anything else → -32602. Top-level `media` must be
  empty or `"screen"` (the engine never applies print
  stylesheets).

Note: the engine never animates (no CSS animations /
transitions), so `Reduce` and `NoPreference` behave
identically for rendering — the field exists so media
queries answer truthfully. The existing test asserting
`(prefers-color-scheme: dark)` fails closed at the
default viewport still passes (default Light → dark is
false) — no existing expectation changed. New tests:
`prefers_color_scheme_matches_emulated_scheme`,
`prefers_reduced_motion_matches_emulated_preference`.

### 3.3 `RemoteObject` mapping (honest)

- Primitives → `type` + `value`.
- `undefined` → `type` only; `null` → `type: "object"`
  + `subtype: "null"` + JSON null `value`.
- Objects → `type: "object"`, `subtype` where known,
  `description` generic `"Object"` (no object
  introspection API exists in veyra-js), NO `value`,
  NO `preview` — but a REAL `objectId` (the id
  `boa_to_host` issued; resolvable via
  `Runtime.callFunctionOn`). The plan's "no objectId"
  rule was changed because the ids were already real
  and resolvable — fabricating their absence would have
  hidden a working capability.
- Numbers JSON cannot represent (`NaN`, `±Infinity`,
  `-0`) use CDP's `unserializableValue`.
- A throwing expression → an `exceptionDetails` result,
  not a transport error. `returnByValue: false` does
  NOT strip `value` from primitives (Chrome keeps it;
  an earlier implementation stripped it wrongly).
  Objects are serialized only when the client asks for
  `returnByValue: true` (M30 — see §3.10): before M30
  `Runtime.evaluate('({a:1})', {returnByValue: true})`
  returned the handle, not the serialized object (that
  was the M29 Playwright hang).
- Host-error classification in `callFunctionOn`: exact
  messages `"Could not find object with given id"`,
  `"functionDeclaration did not evaluate to a function"`,
  `"no JavaScript runtime: no document loaded"`,
  `"promise did not settle after draining jobs"`, or
  prefix `"no such target: "` → transport error -32602;
  anything else is a JS throw → `exceptionDetails`.
  (Edge: a page throwing an error whose message exactly
  equals one of those strings would be misclassified —
  vanishingly unlikely.)

### 3.4 Events (all real, none fabricated)

- `Target.targetCreated` / `targetDestroyed` /
  `targetInfoChanged` (gated on `setDiscoverTargets`),
  auto-attach on create when `setAutoAttach` is on
  (idempotent per target per connection).
- `Page.loadEventFired` — emitted AFTER the
  `Page.navigate` response (the engine loads
  synchronously inside the one command; the event
  arrives after the response — honest ordering for a
  synchronous engine). In Chrome's order for a fast
  load: `Page.frameNavigated` → `Page.lifecycleEvent`
  ×3 (`init`, `DOMContentLoaded`, `load`) →
  `Page.loadEventFired`. All true: the document really
  passed those milestones inside the one synchronous
  load. `frameNavigated` + `loadEventFired` are gated
  on `page_enabled`; `lifecycleEvent` additionally on
  `lifecycle_enabled`.
- `Runtime.executionContextCreated` (on attach) /
  `executionContextDestroyed` (on detach/close), plus
  the `ContextsRecreated` re-emission after navigation
  (§2.2.9).
- `Runtime.consoleAPICalled` — WIRED, not polled: the
  actor diffs `console_logs()` length before/after each
  JS-executing command (`console_new`) and the server
  emits events from that diff. If the runtime was
  recreated (shorter log), all of it is new.

### 3.5 Method-not-found (-32601)

DOM, Network (beyond enable/disable), Input, Fetch,
Accessibility — whole domains. Plus `Runtime.getProperties`.
(`Page.getLayoutMetrics` was here until M25 — implemented,
see §3.7.)

### 3.6 Follow-ups (recorded, not built)

Real isolated worlds; object previews /
`Runtime.getProperties`; `Page.captureScreenshot`
jpeg / clip / beyond-viewport; multi-frame
`getFrameTree`; auth token for the DevTools port; TLS
on the DevTools port; `veyra devtools --url`; headless
shell; multi-process targets; WebSocket compression
(`permessage-deflate`); downloads
(`Browser.setDownloadBehavior` accepted but inert).
**M23 update: `MutationObserver` TIDAK LAGI follow-up** — sudah
diimplementasikan (lihat `docs/MUTATION_EVALUATION.md`). Blocker
Playwright screenshot berikutnya yang terbukti Gate 2 M23:
**`window.addEventListener`/`removeEventListener` tidak ada**,
lalu `Page.getLayoutMetrics` (di atas).
**M24 update: `window.addEventListener` / `removeEventListener` /
`dispatchEvent` + `Event` / `CustomEvent` TIDAK LAGI follow-up**
— sudah diimplementasikan (lihat
`docs/WINDOW_EVENTS_EVALUATION.md`). Blocker Playwright
screenshot berikutnya yang terbukti Gate 1 M24:
**`Page.getLayoutMetrics`** (`Protocol error
(Page.getLayoutMetrics): Method not found`).
**M25 update: `Page.getLayoutMetrics` TIDAK LAGI follow-up**
— sudah diimplementasikan (lihat
`docs/LAYOUT_METRICS_EVALUATION.md`). Blocker Playwright
screenshot berikutnya yang terbukti Gate 1 M25: **`clip` di
`Page.captureScreenshot`** (`clip is not supported`).

### 3.7 `Page.getLayoutMetrics` (M25)

Implemented, all six fields, real numbers from the layout
engine. `Engine::layout_metrics()` (veyra-engine-api) returns
viewport + scrollable content size (root `overflow_size`,
`compute_overflow`); `EngineCommand::LayoutMetrics` +
`EngineActor::layout_metrics` (M21 pattern); the server arm
returns `layoutViewport` / `visualViewport` / `contentSize` /
`cssLayoutViewport` / `cssVisualViewport` / `cssContentSize`
as plain `f64` numbers. `deviceScaleFactor` is always 1
(Emulation handler errors otherwise), so device pixels == CSS
pixels and the deprecated and css* variants are numerically
identical. No scrolling / pinch zoom exists, so all offsets
are 0 and `scale` / `zoom` are 1 — honest, not guessed.
`Page.captureScreenshot` untouched (`clip` still errors).
Measured values: fixture 800×600 @800×600 →
contentSize {0,0,800,600}; same fixture @1280×720 →
{0,0,1280,600}; 2000px-wide div @1280×720 → {0,0,2000,100};
empty document (blank tab) → {0,0,800,0} (real root
`overflow_size`, not the viewport fallback — a tree exists).
Rust tests: 6 new in `tests/integration.rs`
(`layout_metrics_basic_values`, `layout_metrics_resize`,
`layout_metrics_overflow`, `layout_metrics_empty_document`,
`layout_metrics_no_params`,
`layout_metrics_missing_target_is_an_error`). Raw-WS smoke:
`tests/client/cdp-layout-metrics.mjs` (exit 0).

### 3.8 `Page.captureScreenshot` `clip` (M26)

Implemented: a REAL pixmap crop, not an ignored clip.
`Engine::composite_png_clipped(width, height, clip)` in
veyra-engine-api intersects the clip with the viewport
BEFORE rasterizing (a fully-outside clip errors without
wasting a frame), then row-copies the intersection out of
the composited pixmap into a new `Pixmap` and `encode_png`s
that. `ClipRect { x, y, width, height }` is integer pixels
(the server rounds float clips to the enclosing integer
rect: floor origin, ceil far edge — Playwright's
`enclosingIntSize` rule; negative origins clamp to 0 with
the extent shrunk by the same amount). `EngineCommand::
Screenshot` carries `clip: Option<ClipRect>` (`None` = whole
viewport, the M21 behaviour); `parse_clip` in server.rs
validates before rendering (non-object, missing/non-numeric
fields, NaN/infinite, `w/h <= 0` → `INVALID_PARAMS`;
`scale` must be 1 or absent — Veyra rasterizes at 1x and
has no resampling, the same honest refusal as the Emulation
dsf rule; `clip: null` = absent). `captureBeyondViewport:
true` and `format != png` still error; `fromSurface` /
`optimizeForSpeed` accepted-and-ignored; `quality` ignored
for png. BiDi untouched except the mechanical
`actor.screenshot(target_id, None)` call site (clip in BiDi
still `unsupported operation`). Rust tests: 11 new in
`tests/integration.rs` (full-viewport, red/blue sub-rects
with ALL pixels asserted, partial-outside → 100×600,
negative-origin → 50×100, fully-outside → error, invalid
clips → error, scale 2 → error, no-clip unchanged,
beyond-viewport/jpeg still error, fractional →
100×100 enclosing). Raw-WS smoke:
`tests/client/cdp-screenshot-clip.mjs` (exit 0, IHDR
100×100). **Playwright `page.screenshot()` is GREEN for
the first time** (Gate 1 M26, see §4).

### 3.9 CDP DOM domain (M27)

Implemented: `DOM.enable`/`disable` (accept-only),
`DOM.getDocument` (depth default 1, -1 = whole subtree),
`DOM.requestNode` + `DOM.setChildNodes` events (one per
ancestor, root-first), `DOM.describeNode`, `DOM.resolveNode`,
`DOM.getContentQuads`, `DOM.getBoxModel`,
`DOM.scrollIntoViewIfNeeded` (honest no-op: no scrolling
exists). New `DomRegistry` owned by the Engine
(`crates/veyra-engine-api/src/dom.rs`, keyed by `NodeRef`,
monotonic counter, reset per navigation; **`nodeId ==
backendNodeId`** by design). `DOM.Node` serialized in one
place (`node_json`); `frameId`/`contentDocument` absent
(no iframes — never fabricated). Geometry read from the
layout tree: block = one content quad, pure-inline = one
quad per line fragment (a pure-inline element's own box is
the UNION of its fragments, so it cannot stand in for the
content quad); detached check (walk the `parent` Weak chain)
runs BEFORE the layout lookup; geometry error strings
EXACTLY `"Node does not have a layout object"` /
`"Node is detached from document"`. Out-of-scope DOM
methods (`getFrameOwner`, `setFileInputFiles`, mutations,
`DOMSnapshot`) return `unknown method` (-32601). Two
documented deviations: the margin quad uses the
post-collapse stored margin (Chrome uses pre-collapse);
a pure-inline element's box model is a first-fragment
approximation.

Two baseline prerequisites fixed inside M27 (the Gate 1
baseline found them, and the gate cannot pass without
them): (1) the engine thread stack raised from the Rust
default 2 MiB to **64 MiB** — Playwright's ~15-level-deep
nested `callFunctionOn` arguments overflowed it (Boa 0.22
costs ~400–470 KB native stack per level; measured: CLI
8 MiB thread crashes at depth 20, engine thread at depth
5; depths 5/12/50/100 now evaluate fine). The CLI
(`veyra js`) still runs on the 8 MiB main thread, so deeply
nested literals remain a CLI-only limit. (2) Three Runtime
prerequisites: `subtype: "node"` on node RemoteObjects
(Playwright only builds an `ElementHandle` when
`subtype === "node"`), `Runtime.getProperties` (at M27, no
enumerability reported — Boa 0.22 has no descriptor query;
M31 fixed this via `Object.keys` — see §3.11),
`Runtime.releaseObject`. BiDi untouched — `locateNodes`
is M28. Rust tests: 15 new in `tests/integration.rs`
(hand-computed fixture geometry; inline span = 60 quads,
one per word; depth-100 literal regression test). Raw-WS
smoke: `tests/client/cdp-dom.mjs` (exit 0,
`{"ok":true,"targetBackendNodeId":8,"contentQuad":[35,35,
235,35,235,135,35,135],"boxWidth":230,"boxHeight":130}`).
Playwright DOM Gate 1 (`playwright-dom-mo.mjs`) is RED at
the next named gap: node `dispatchEvent` (M24 did
`window.dispatchEvent` only; Playwright's
`_markAsTargetElement` calls it before every ElementHandle
action) — see §4. See `docs/DOM_EVALUATION.md`.

### 3.10 `returnByValue` untuk hasil objek (M30)

`Runtime.evaluate` dan `Runtime.callFunctionOn` kini
membaca `returnByValue` (sebelumnya diabaikan sama sekali
— penyebab hang Gate 1 Playwright di M29). Satu helper
`maybe_add_return_value` (server.rs) di branch `Ok` kedua
arm, SETELAH `subtype: "node"`: bila `returnByValue: true`
dan hasil `JsValue::Object(id)`, panggil
`actor.serialize_object(target_id, id, u32::MAX)` (mesin
M23, dipakai BiDi — tidak ada EngineCommand baru);
`Some(json)` → sisipkan `"value": json` (objectId tetap
ada; array juga dapat `subtype: "array"`); `None`
(function/node/date/circular/getter-throws) → handle-only
tanpa `value`. Primitif tidak berubah;
`returnByValue: false`/absen → perilaku M21 byte-identik.
Komentar lama yang salah di kedua arm + `protocol.rs`
("objects never carry value") diperbarui. Rust tests:
9 baru `return_by_value_*` + `runtime_evaluate_mapping`
diperbarui (`({v: 7})` kini `value == {"v": 7.0}`).
Raw-WS smoke: `tests/client/cdp-return-by-value.mjs`
(exit 0, `{"ok":true}`). Playwright DOM Gate 1
(`playwright-dom-mo.mjs`) TIDAK LAGI HANG: `$ +
textContent OK` — berhenti di langkah berikutnya yang
bernama jelas, `page.$$('li')` → 0 item, karena
`Runtime.getProperties` tidak melaporkan `enumerable`
(deviasi M27; driver Playwright melewati semua properti
tanpa `enumerable: true`) — kandidat M31. (DONE in M31 —
see §3.11.) Lihat `docs/RETURN_BY_VALUE_EVALUATION.md`.

### 3.11 `enumerable` di `Runtime.getProperties` (M31)

`Runtime.getProperties` kini mengirim `"enumerable"` per
properti — jujur, dari mesin JS sendiri. `ObjectProperty`
mendapat field `enumerable: bool` (runtime.rs); helper baru
`BoaRuntime::enumerable_keys` memanggil `Object.keys`
secara native lewat konstruktor `Object` INTRINSIK realm
(bukan `globalThis.Object` yang bisa di-shadow page),
sekali per objek (per link prototype bila
`ownProperties: false`); `Object.keys` tidak memanggil
getter dan tidak butuh query deskriptor — Boa 0.22 memang
tidak punya yang publik (`__get_own_property__` adalah
`pub(crate)`). Array: indeks enumerable, `length` TIDAK
(non-enumerable — asersi yang membedakan implementasi
jujur dari blanket-`true`); `defineProperty`
non-enumerable → `false`; inherited dihitung per link.
`writable`/`configurable` TIDAK dilaporkan (butuh
`getOwnPropertyDescriptor` per key — milestone terpisah).
Rust tests: 7 baru `get_properties_enumerable_*` +
`runtime_get_properties_array` diperluas (indeks true,
`length` false) + 2 unit test `enumerable_keys_*` di
`runtime.rs` (membuktikan langkah enumerable tidak
memanggil getter — pemisahan yang tidak bisa diuji di
level CDP karena langkah baca-nilai M27 memanggil getter).
Raw-WS smoke: `tests/client/cdp-get-properties-enumerable.mjs`
(exit 0, `{"ok":true}`). Playwright DOM Gate 1
(`playwright-dom-mo.mjs`): `$ + textContent OK`,
`$$ count OK` — berhenti di langkah berikutnya yang
bernama jelas, `page.waitForSelector('#late')` timeout
5 detik, karena server CDP tidak pernah men-tick timer JS
(`Engine::tick_js` ada tapi tidak dipanggil saat client
menunggu; `setTimeout(300)` fixture tidak pernah jalan —
kandidat M32). `requestAnimationFrame` masih `undefined`
(gap terpisah). Lihat
`docs/GET_PROPERTIES_ENUMERABLE_EVALUATION.md`.

### 3.12 Engine thread men-tick timer JS (M32)

`engine_thread_main` (actor.rs) memakai
`rx.recv_timeout(TICK_INTERVAL)` 10 ms dan memanggil
`engine.tick_js(Instant::now())` pada tiap timeout —
`setTimeout`/`setInterval` kini jalan selagi client
menunggu, tanpa command baru, tanpa thread baru, tanpa
perubahan semantik timer. CDP dan BiDi sama-sama dapat
timer karena keduanya start dari `EngineActor` yang sama.
Cost idle terukur: median ~7,6 µs/tick (profil debug,
10.000 tick) — ~0,08% satu core pada 100 tick/detik;
kadens 10 ms dipertahankan sesudah evaluasi ulang
(lihat `docs/TIMER_TICK_EVALUATION.md` §2.4).
Komentar `Engine::tick_js` diperbarui: "no background
thread" tidak lagi benar untuk server automation.

Perubahan perilaku yang diakui: `tick` memanggil
`drain_jobs()`, jadi callback MutationObserver kini jalan
dalam ~1 interval tick sesudah mutasi — nuansa M23
(double-await) tidak lagi berlaku di bawah server
automation (pointer di `MUTATION_EVALUATION.md` §9).

Rust tests: 4 baru `timer_tick_*` (timeout fires,
interval repeats, clear prevents, throwing callback
survives). Raw-WS smoke: `tests/client/cdp-timer-tick.mjs`
(exit 0, `{"ok":true}` — `#late` muncul + interval
naik + `requestAnimationFrame` masih `undefined`).
Playwright DOM Gate 1 (`playwright-dom-mo.mjs`): `$ +
textContent OK`, `$$ count OK` — `#late` kini MUNCUL
(12× "locator resolved to hidden"), tapi
`waitForSelector` MASIH timeout: blocker berikutnya
adalah `Node.isConnected` yang belum ada — `elementState`
Playwright memeriksa `!element.isConnected` sebelum
`computeBox`, dan mengembalikan `error:notconnected`
(dibuktikan probe raw CDP; koreksi terhadap analisis
M31 §5). Lihat `docs/TIMER_TICK_EVALUATION.md`.

### 3.13 `Node.isConnected` (M33)

Accessor read-only di `build_node_proto`
(`crates/veyra-js/src/bindings.rs`, pola M29):
parent-chain walk via `parent_node` sampai `Document` —
`true` bila mencapai Document, `false` bila tidak.
Document sendiri → `true`; `createElement` yang belum
di-append → `false`; subtree detached → `false`
(anti-blanket-true, dibuktikan 3 tes `false`).
`removeChild` sudah ada sebagai API detach publik, jadi
tes append-lalu-lepas tidak butuh API baru. Tidak ada
state baru, tidak ada perubahan `veyra-dom`/protocol/
layout/paint/style.

Rust tests: 8 baru `node_isconnected.rs` (document,
documentElement, elemen, text node → `true`; detached,
subtree detached, append-lalu-`removeChild` → `false`;
`instanceof Node` tetap benar). Raw-WS smoke:
`tests/client/cdp-node-isconnected.mjs` (exit 0,
`{"ok":true}` — `#late` `isConnected === true`,
detached `=== false`). Playwright DOM Gate 1
(`playwright-dom-mo.mjs`): `$ + textContent OK`,
`$$ count OK`, **`waitForSelector OK`**,
**`locator textContent OK`** — `notconnected` hilang —
lalu `FAIL boundingBox: expected a box, got null`.
Akarnya BUKAN di M33: `DOM.getBoxModel` dipanggil driver
dengan objectId `"20"` yang sudah di-release driver
sendiri — Veyra menjawab `-32602 "Could not find object
with given id"` (log `DEBUG=pw:protocol`). Penyebab:
`DOM.resolveNode` mengembalikan objectId STABIL per node
(`object_id_for_node` memakai wrapper cache), sementara
Chrome minting id baru tiap resolve — me-release satu
handle sementara ikut membunuh handle `target` yang masih
hidup. Gap berikutnya yang bernama: kesegaran objectId
CDP (kandidat M34). Dua koreksi terhadap audit plan
§2.3: `Frame.waitForSelector` TIDAK mengecek "stable"
(hanya `elementState(node, "visible")` langsung —
stability check hidup di jalur actionability, bukan
`waitForSelector`), dan `locator.textContent()` membaca
`element.textContent` langsung, bukan lewat
`elementText()`/`instanceof HTMLInputElement`. Lihat
`docs/NODE_IS_CONNECTED_EVALUATION.md` §5.

### 3.14 ObjectId segar per `resolveNode` (M34)

`object_id_for_node` (`crates/veyra-js/src/runtime.rs`)
tidak lagi mengembalikan id STABIL dari wrapper cache:
`wrap_node` seperti biasa (wrapper identity tetap SATU
per node lewat cache), lalu mint id SEGAR via
`next_ref_id` dan simpan wrapper yang SAMA di bawah
`__obj_{fresh}` — pola `boa_to_host` (jalur evaluate /
callFunctionOn, yang sudah segar sejak M27). Tiap resolve
mendapat id SENDIRI, jadi me-release satu handle tidak
pernah membunuh handle lain ke node yang sama (Chrome
juga begitu). `release_object` TIDAK berubah (hapus tepat
`__obj_{id}` yang diminta — bukan no-op, bukan refcount);
`resolve_object` / `node_for_object_id` / `boa_to_host` /
`wrap_node` / `wrapper_cache` TIDAK disentuh;
`DOM.requestNode` dan domain DOM lain TIDAK disentuh.
Komentar `dom_resolve_node` (engine-api `dom.rs:408`)
yang mengklaim resolve mengembalikan "id yang sama dengan
yang `Runtime.evaluate` kembalikan" diperbarui — klaim
itu kini salah dengan sengaja.

Rust tests: 1 baru `dom_resolve_node_fresh_ids`
(integration.rs — resolve dua kali → dua id BERBEDA,
keduanya `getBoxModel` OK, release pertama → kedua masih
OK, release kedua → error "Could not find object with
given id"; tes ini GAGAL sebelum fix, `"2" vs "2"`).
Raw-WS smoke: `tests/client/cdp-objectid-fresh.mjs`
(exit 0, `{"ok":true}`). Playwright DOM Gate 1
(`playwright-dom-mo.mjs`): **HIJAU PENUH — pertama dalam
sejarah Veyra** — `$ + textContent OK`, `$$ count OK`,
`waitForSelector OK`, `locator textContent OK`,
`boundingBox OK: {"x":0,"y":0,"width":200,"height":100}`,
`hidden boundingBox null OK`, `{"ok":true}`. Rantai
"lanjut sampai gate hijau" SELESAI di M34. Catatan
kebocoran (bukan gate): tiap resolve meninggalkan satu
entri `__obj_*` sampai di-release — model yang sama
dengan evaluate. Lihat
`docs/OBJECTID_FRESH_EVALUATION.md`.

### 3.15 `requestAnimationFrame` + `performance` + `Element.getBoundingClientRect()` (M35)

Tiga API yang dibutuhkan stability check Playwright —
ketiganya `undefined` sebelum M35. `requestAnimationFrame`
/ `cancelAnimationFrame` global (callback di-queue di
`HostState`, di-drain `BoaRuntime::tick` sesudah timer,
snapshot semantics: registrasi selama drain jalan di tick
berikutnya; argumen = timestamp `performance.now()`; tidak
ada thread baru, tidak ada perubahan kadens M32).
`performance` global (`now()` = ms sejak time origin yang
ditangkap SEKALI saat `HostState` dibuat — BUKAN
`state.now` — + `timeOrigin` epoch ms). `Element.
getBoundingClientRect()` mengembalikan plain object
`{x, y, width, height, top, left, right, bottom}` (BUKAN
`DOMRect`) = border box, viewport-relative; inline =
union seluruh fragment garisnya; tanpa layout box =
semua nol; tanpa hook (runtime telanjang) = `TypeError`,
bukan nol palsu. Bridge lewat `LayoutHook` di `HostState`
(preseden `fetch_hook`), didukung geometry map engine
yang di-refresh tiap rebuild layout; `evaluate_js` /
`evaluate_js_awaited` / `call_function_on` layout dulu
(no-op saat tree bersih — diverifikasi `layout_count`).

Satu deviasi yang didokumentasikan: `await_promise_value`
kini memompa `tick` selagi menunggu promise — tanpa ini
Gate 1 tidak mungkin hijau by construction (driver
meng-await stability promise di DALAM satu
`callFunctionOn`, dan tidak ada tick yang jalan selama
satu command; probe pre-M35 membuktikan error "promise
did not settle"). Timer masa depan / fetch tetap error
yang sama (tidak ada real-time waiting).

Rust tests: 9 baru `raf_rect.rs` (rAF fires on tick,
id dari 1, timestamp naik persis delta tick,
drain-next-tick, cancel, throwing callback, TypeError
non-function + no-hook) + 3 rect VALUE di
`integration.rs` (`#target` → (20,20,230,130) — margin
20 menaruh origin di 20,20, BUKAN (0,0) seperti tertulis
di plan §3; `#hidden` → semua nol; span inline =
union fragment dari `getContentQuads`) + 1 layout
no-op (`evaluate_lays_out_once_then_is_noop_when_clean`).
Raw-WS smoke: `tests/client/cdp-raf-rect.mjs` (exit 0,
`{"ok":true}` — rect 200×100, hidden nol,
`performance.now()` naik, rAF promise settle dalam SATU
evaluate `awaitPromise`, cancel). Playwright stability
Gate 1 (`playwright-stable.mjs`): **MERAH —
`elementHandle.waitForElementState: TypeError: not a
callable function`** — driver `retarget()` memanggil
`element.matches()` (undefined) sebelum `closest()`
(juga undefined); keduanya di luar scope M35 (kandidat
M36). Probe polyfill membuktikan keduanya SATU-SATUNYA
blocker: dengan `matches`/`closest` dari sisi page,
seluruh Gate 1 hijau (`{"ok":true}`, rect 200×100, rAF
timestamp numerik, `performance.now()` naik). Regresi
`playwright-dom-mo.mjs` tetap HIJAU (output byte-identik
M34). Lihat `docs/RAF_RECT_EVALUATION.md`.

### 3.16 `Element.matches` + `Element.closest()` (M36)

Keduanya dibangun native di Element prototype, di atas
engine selector yang sama dipakai `querySelector`:
`matches` = satu panggilan ke `matches_selector_str`
(bindings.rs:73); `closest` jalan naik `parentElement`
dari elemen itu sendiri, panggil `matches` di tiap
ancestor, pertama cocok menang atau `null`. Selector
tidak valid = `SyntaxError` (format pesan
`select_descendants`), bukan `false` diam-diam; argumen
bukan string = `TypeError`. Tidak ada perubahan engine
selector: semua selector `retarget` (comma list,
`[attr]`, `[attr=value]`, tag case-insensitive) SUDAH
ditangani — dibuktikan 8 tes baru
`crates/veyra-js/tests/matches_closest.rs` (termasuk
semua string selector `retarget` verbatim) + Gate 2
raw-CDP `cdp-matches-closest.mjs` (exit 0,
`{"ok":true}`). **Gate 1 Playwright stability
(`playwright-stable.mjs`) HIJAU pertama kali**
(`waitForElementState('stable')` resolve, rect 200×100,
rAF timestamp numerik, `performance.now()` naik —
`{"ok":true}`, exit 0). Regresi
`playwright-dom-mo.mjs` tetap HIJAU (output byte-identik
M34/M35). Lihat `docs/MATCHES_CLOSEST_EVALUATION.md`.

### 3.17 Full click — `MouseEvent` + `getComputedStyle` + hit-test + CDP `Input.dispatchMouseEvent` (M37)

Jalur klik Playwright lengkap, dari actionability check
sampai event mouse asli. JS: `MouseEvent` (constructor +
prototype di atas `Event.prototype`; `clientX`/`clientY`,
`screenX`/`screenY` default = client, `button`,
`buttons`, `detail` = click count, `relatedTarget`;
tanpa `new` = `TypeError`; `isTrusted` TIDAK PERNAH
di-fake — interceptor driver mengabaikan event
untrusted dan `stop()` mengembalikan `"done"`),
`window.getComputedStyle` (SNAPSHOT, bukan live —
tujuh props camelCase yang dibaca driver + `getPropertyValue`
kebab-case; pseudo non-kosong = deklarasi kosong;
non-Element = `TypeError`; `cursor` jujur `""` karena
tidak dimodelkan), `document.defaultView` (getter
read-only, objek yang sama dengan `window`),
`Element.checkVisibility` (default: `display: none` di
diri + ancestor; `checkVisibilityCSS` tambah
`visibility`; `checkOpacity` tambah `opacity: 0`), dan
`document.elementFromPoint`/`elementsFromPoint` (via
`HitTestHook`; koordinat non-finite → `null`/`[]`).
Engine: `dom::hit_test` (DFS atas geometry map M35 —
terdalam menang, tie → terakhir dalam urutan dokumen;
zero-area dikecualikan; text node bukan target) +
`style_snapshot` (peta `Rc<ComputedStyle>` per elemen,
diisi di `computed_styles()`, pola yang sama dengan
geometry map M35 — plan §3.1 "pasang
`computed_style_for` langsung sebagai hook" TIDAK BISA
diimplementasikan apa adanya karena metodenya `&mut
self`) + `Engine::dispatch_mouse_event` (`Moved` →
`mousemove`; `Pressed` → `mousedown`; `Released` →
`mouseup` + `click` + `dblclick` bila `clickCount >= 2`;
titik kosong = no event, Ok). DevTools: arm
`Input.dispatchMouseEvent` (`mouseMoved`/`mousePressed`/
`mouseReleased`; `mouseWheel` → error `"unsupported
operation"`; tipe lain → error; `back`/`forward` →
error; `modifiers`/`force` diterima lalu diabaikan);
`DOM.scrollIntoViewIfNeeded` (M27) dibuktikan tes,
tidak dibangun ulang. **Gate 1 `playwright-click.mjs`
HIJAU, exit 0** — `locator.click()` → count 1,
`page.mouse.click()` → 2, `dblclick()` → 4,
`inner.click()` (span terdalam, bubbling) → 5,
`hover()` OK, `disabled.click()` throw "not enabled",
`hidden.click()` throw "not visible" (langkah 7 ini
bukti trio `defaultView` + `checkVisibility` bekerja:
`display:none` terdeteksi HANYA karena ketiganya
mendarat bersamaan). Gate 2 raw-CDP
`cdp-input-mouse.mjs` HIJAU (`{"ok":true}`), exit 0.
Regresi `playwright-dom-mo.mjs` + `playwright-stable.mjs`
tetap HIJAU, byte-identik. Dua bug pre-existing ditemukan
dan DICATAT (bukan diperbaiki di M37): UA sheet tanpa
aturan `button` (bare `<button>` = `display: inline`,
abaikan `width`/`height` — Chrome `inline-block`) dan
`DOM.resolveNode` by `objectId` rusak (arm membuang
`objectId`). Lihat `docs/CLICK_EVALUATION.md`.

### 3.18 Keyboard — focus model + input value model + `KeyboardEvent`/`InputEvent` + CDP `Input.dispatchKeyEvent`/`Input.insertText` (M38)

Jalur keyboard Playwright lengkap: `locator.fill()` /
`locator.type()` / `locator.press()` / `page.keyboard.*`
di atas CDP. JS: focus model (`HostState.active_element`,
`document.activeElement` → node terfokus atau `<body>`
bila `None`, `document.hasFocus()` selalu `true` —
single-window, `Node.getRootNode()`; `HTMLElement.focus()`
/ `blur()` — hanya untuk `input`/`textarea`/`select`/
`button`, `<a href>`, `tabindex`, `contenteditable`;
`disabled` tidak pernah bisa fokus; fokus ulang =
no-op TANPA re-dispatch — driver memanggil `focus()`
2× di `focusNode`; urutan unfocus `change` (bila nilai
berubah sejak fokus — perilaku Chrome, `value_at_focus`)
→ `focusout` → `blur`, `focus`/`blur` tidak bubble,
`focusin`/`focusout` bubble; semua lewat SATU walk
`dispatch_event_at_node` M28), input value model
(`HostState.input_state` per node-pointer: `value`,
`selection_start/end`, `anchor` internal,
`default_value`, `value_at_focus`; `value` get/set —
set TIDAK dispatch event, caret ke akhir,
`type=number` + nilai non-numerik → `""`;
`type` lowercased, default `"text"`; `defaultValue`;
`selectionStart`/`selectionEnd` get/set dengan clamp,
`selectionStart > selectionEnd` → collapse ke nilai
itu; `setSelectionRange`, `select()`; caret = indeks
CHAR, bukan UTF-16 — beda untuk karakter astral),
`KeyboardEvent` + `InputEvent` (constructor + prototype
di atas `Event.prototype` — TIDAK ADA `UIEvent`;
`key`/`code`/`keyCode`/`charCode`/`which`/`location`/
`repeat`/`ctrlKey`/`shiftKey`/`altKey`/`metaKey`/
`getModifierState`; `data`/`inputType`/`isComposing`
selalu `false`; tanpa `new` = `TypeError`). Engine:
`BoaRuntime::insert_text` (`beforeinput` cancelable →
bila dicegah, berhenti → ganti seleksi → `input`;
tanpa target editable = no-op) +
`BoaRuntime::dispatch_key_event` (mask CDP 1=Alt,
2=Ctrl, 4=Meta, 8=Shift; `keyDown`/`rawKeyDown` →
`keydown` → `keypress` (charCode = char, Enter = 13)
→ `beforeinput` → insert → `input`; Enter di textarea
= `insertLineBreak` + `"\n"`, di input satu-baris =
tanpa insert; `Backspace`/`Delete` =
`deleteContentBackward`/`deleteContentForward`;
panah = pindah caret, Shift = perpanjang seleksi, tanpa
event; `ArrowUp`/`Down` di textarea = pindah baris;
`Tab`/Escape/F-keys = keydown saja — TIDAK ADA
traversal fokus, TIDAK ADA submit form; `keydown` yang
dicegah menekan keypress + edit; `keyUp` = `keyup`
saja) — logika edit tinggal di `BoaRuntime`, engine
hanya routing lewat `EngineCommand` baru (pola
`DispatchMouseEvent` M37). DevTools: arm
`Input.dispatchKeyEvent` (`keyDown`/`rawKeyDown`/
`keyUp`/`char`; `unmodifiedText`/`commands` diterima
lalu diabaikan; tipe lain → error) + `Input.insertText`
(`text` wajib; balasan `{}` apa pun hasilnya —
Chrome-like); `Input.dispatchTouchEvent` TETAP
unimplemented (fallback CDP `METHOD_NOT_FOUND` -32601
"Method not found" — string `"unknown method"` milik
server BiDi, bukan CDP). **Gate 1
`playwright-keyboard.mjs` HIJAU, exit 0** —
`fill #name` → `"Elfan"` (`input` 1×), `fill #bio` →
`"hello"` (`change` #name 1× — change datang saat blur,
bukan saat fill, karena driver TIDAK PERNAH dispatch
`change` sendiri), `fill #age` (number) → `"25"`,
`type('!')` → `"!Elfan"` (caret di 0 — driver
`focusNode` memanggil `setSelectionRange(0,0)` karena
#name kehilangan fokus; BUKAN append),
ArrowRight ×2 + Backspace → `"!Efan"`, `press('Enter')`
→ keydown/keyup tercatat, disabled throw "not enabled",
readonly throw "not editable", bare `<button>`
`boundingBox()` = 200×100 di (0,0) — bukti perbaikan
UA sheet lewat driver. Gate 2 raw-CDP
`cdp-input-keyboard.mjs` HIJAU (`{"ok":true}`), exit 0.
Regresi `playwright-dom-mo.mjs` +
`playwright-stable.mjs` + `playwright-click.mjs` tetap
HIJAU, byte-identik. **Dua perbaikan kecil M37 §7
SELESAI di sini:** UA sheet + SATU aturan
`button { display: inline-block; }` (tidak ada aturan
lain) dan `DOM.resolveNode` by `objectId` (objectId
diteruskan arm → actor → engine). **Ditemukan, dicatat,
bukan diperbaiki di M38:** `<input>`/`<textarea>` tanpa
ukuran eksplisit di-layout 0 tinggi (tanpa intrinsic
size form control) — driver menganggapnya "not visible";
gate bekerja dengan ukuran eksplisit di fixture. Lihat
`docs/KEYBOARD_EVALUATION.md`.

### 3.19 Network events — `Network.enable`/`disable`/`getResponseBody` + engine `NetworkLog` (M39)

Jalur observasi jaringan Playwright lengkap:
`page.on('request' | 'response' | 'requestfinished' |
'requestfailed')`, `goto(..., { waitUntil:
'networkidle' })`, `waitForLoadState('networkidle')`,
`response.body()`. Engine mencatat tiap fetch ke
`NetworkLog` (`crates/veyra-engine-api/src/network.rs`):
`requestWillBeSent` → `responseReceived` →
`loadingFinished` (atau `loadingFailed`), di-drain actor
sesudah tiap call yang bisa fetch (navigate — SEBELUM
`LoadFired`, dan sesudah navigate GAGAL juga — evaluate,
`callFunctionOn`, `createTarget`, tick timer 10 ms) lalu
di-broadcast sebagai `TargetEvent::NetworkEvents`; server
meneruskan hanya ke session dengan `Network` enabled
(`Session.network_enabled`).

Yang membuat `networkidle` driver bekerja: triplet yang
tepat per fetch — driver melacak in-flight dari event
itu, bukan dari timer Veyra. Redirect memakai SATU
requestId, `requestWillBeSent` ke-2 membawa
`redirectResponse` (302) — diverifikasi dari driver
(`_handleRequestRedirect` lookup by requestId).
`loadingFailed.errorText` adalah nama Chrome `net::ERR_*`
asli (`veyra_net::net_error_text`; driver menyimpannya
verbatim sebagai `request.failure().errorText`, jadi
pesan internal Veyra akan bocor ke user apa adanya).
`isNavigationRequest = requestId === loaderId && type ===
"Document"` — karena itu actor mint loader id SEBELUM
fetch dan meneruskannya lewat
`navigate_with_loader` (kode lama mint SETELAH navigate
— persis yang dibalik M39).

Perubahan perilaku yang disengaja: `navigate_network`
kini `fetch_raw` — status 4xx/5xx LOAD sebagai dokumen
(Chrome: 404 adalah halaman, bukan kegagalan navigasi;
driver mengharapkan `loadingFinished` dengan status itu
dan `requestfailed` tetap kosong). Hanya kegagalan
transport (DNS/connect/TLS/timeout) yang menggagalkan
navigasi. `RedirectHop { url, status, location, headers
}` direkam di `HttpResponse.redirects`; `LoadedResource`
membawa `headers` + `redirects` + `final_url` asli
(bukan `{}`); `ResourceError.http_response` membawa
respons yang diterima tapi ditolak loader (4xx/5xx,
content-type, over-cap) supaya tetap dapat
`responseReceived` + `loadingFinished` yang jujur.
`fromDiskCache` SELALU `false` (cache Veyra in-memory,
bukan disk). `data:` URL tidak pernah di-emit. Badan
disimpan per dokumen (cap 32 MiB total) untuk
`getResponseBody`; over-cap → error jujur `"body not
retained"`. **Gate 1 `playwright-network.mjs` HIJAU,
exit 0** — goto `/` networkidle (doc+css+js+img, semua
200, finished == requests, failed kosong,
`response.body()` berisi marker), redirect ke `/final`,
404 resolve dengan respons 404 tercatat, host ditolak
reject dengan `requestfailed` ber-`errorText`
`net::ERR_CONNECTION_REFUSED`,
`waitForLoadState('networkidle')` resolve. Gate 2
raw-CDP `cdp-network.mjs` HIJAU (`{"ok":true}`), exit 0.
Regresi `playwright-dom-mo.mjs` +
`playwright-stable.mjs` + `playwright-click.mjs` +
`playwright-keyboard.mjs` tetap HIJAU, byte-identik.
Lihat `docs/NETWORK_EVALUATION.md`.

### 3.20 Touch — `Touch` / `TouchEvent` + `Input.dispatchTouchEvent` + touch emulation + minimal `Target.createBrowserContext` (M40)

`Touch` (konstruktor global, prototype mandiri — BUKAN
`Event`) + `TouchEvent` (prototype merantai ke
`Event.prototype`, tanpa `UIEvent`) + `navigator` minimal
(hanya `maxTouchPoints`) di veyra-js; `BoaRuntime::dispatch_touch_event`
dan `set_max_touch_points` (stub `js`-off ikut). Engine
`dispatch_touch_event` melacak active touch
(`HashMap<id, ActiveTouch>`, di-clear tiap navigasi oleh
`setup_js`): `touchStart` → satu `touchstart` per target
berbeda; `touchMove` → update posisi id yang dikenal (id
tidak dikenal diabaikan, bukan error); `touchEnd` kosong →
akhiri SEMUA active (bentuk yang dikirim driver);
`touchCancel` → `touchcancel`, tidak pernah memicu mouse.
Mouse kompatibel: tepat SATU urutan (mousemove → mousedown
→ mouseup → click, jalur M37) ketika active set kosong DAN
touchstart + touchend keduanya tidak di-cancel, di titik
touch pertama (identifier terendah — `ending` di-sort).
CDP: arm `Input.dispatchTouchEvent` riil (`type` di luar
keempat → error jujur; `touchPoints` hanya `{x, y}` dari
driver — `id` default = indeks, radius 1, force 1;
`modifiers`/`timestamp` diterima-diabaikan);
`Emulation.setTouchEmulationEnabled` dibalik dari error
menjadi sukses (`enabled: true` → `maxTouchPoints` 1 bila
tanpa param). **Minimal `Target.createBrowserContext`** —
plan berasumsi `browser.newContext({ hasTouch: true })`
"langsung jalan"; faktanya driver meng-gate
`page.touchscreen.tap` pada OPSI konteks
(`browserContext._options.hasTouch`, bukan state emulasi
live), dan `newContext` memanggil
`Target.createBrowserContext` yang belum di-arm. M40
menambahkan versi minimal yang jujur: id `ctx-N`, target
di-tag (`Tab::browser_context_id`), `getBrowserContexts`
mendaftarkannya, `disposeBrowserContext` menutup
target-targetnya. **Deviasi yang dicatat keras: konteks
berbagi engine — TIDAK ada isolasi cookie/storage.**
`TouchEvent` menerima dict mentah di daftar touch (lebih
longgar dari Chrome); daftar touch adalah Array JS biasa;
`composed` disimpan tapi tidak punya getter (M24).
**Gate 1 `playwright-touch.mjs` HIJAU, exit 0** —
`page.touchscreen.tap(100, 50)` (ts=1 te=1 clicks=1,
(100,50)#0), `locator('#btn').tap()` (2/2/2), disabled →
"not enabled", hidden → "not visible",
`navigator.maxTouchPoints === 1` di halaman hasTouch,
preventDefault → tanpa click,
`locator.dispatchEvent('touchstart')` (jalur konstruktor
`TouchEvent` injeksi). Gate 2 raw-CDP `cdp-touch.mjs`
HIJAU (`{"ok":true}`), exit 0. Regresi dom-mo + stable +
click + keyboard + network tetap HIJAU, byte-identik.
Lihat `docs/TOUCH_EVALUATION.md`.

## 4. Real-client results (Fase 3)

- **Playwright-core 1.65.0** (`connectOverCDP`) — the
  sole Fase 3 client gate: `playwright-test.mjs`
  passes, exit 0: `{"ok":true,"evaluate":2,"title":
  "Veyra CDP Fixture"}`. (Screenshot deliberately NOT
  via Playwright at M21: its `page.screenshot()` builds an
  InjectedScript whose constructor calls
  `new MutationObserver(...)`, which Veyra did not
  implement — see §3.6. Playwright's screenshot would
  additionally need `Page.getLayoutMetrics`.)
- **M23 update — Playwright `page.screenshot()` retried
  (Gate 2 M23, `playwright-screenshot-mo.mjs`): RED,
  `page.screenshot: TypeError: not a callable function
  (<devtools>:8640:11)`. NOT a MutationObserver error
  anymore — the injected script passes the
  `new MutationObserver(...)` construction. The next
  named gap is `window.addEventListener` /
  `window.removeEventListener` (undefined on window;
  `document.addEventListener` exists), proven by
  reproducing the exact injected script through
  `veyra js` (identical error, +1 line offset). Then
  `Page.getLayoutMetrics` (still unimplemented). M23 is
  DONE on Gate 1 (Puppeteer) + §4 Rust tests — see
  `docs/MUTATION_EVALUATION.md` §5.2.
- **M24 update — Playwright `page.screenshot()` retried
  again (Gate 1 M24, same `playwright-screenshot-mo.mjs`):
  RED, `page.screenshot: Protocol error
  (Page.getLayoutMetrics): Method not found`. NOT a
  MutationObserver error, NOT a `window.addEventListener` /
  `dispatchEvent` / `CustomEvent` error — the injected
  script now passes the `new MutationObserver(...)`
  construction, all `window.addEventListener` calls and the
  `dispatchEvent(new CustomEvent(...))`, and dies on
  `Page.getLayoutMetrics` (still unimplemented). M24 is
  DONE on Gate 2 (Puppeteer, `puppeteer-test-window-events.mjs`,
  exit 0) + 20 Rust tests — see
  `docs/WINDOW_EVENTS_EVALUATION.md` §4.
- **M25 update — Playwright `page.screenshot()` retried
  again (Gate 1 M25, same `playwright-screenshot-mo.mjs`):
  RED, `page.screenshot: Protocol error
  (Page.captureScreenshot): clip is not supported`. NOT a
  `getLayoutMetrics` error anymore — the injected script now
  passes `new MutationObserver(...)`, all
  `window.addEventListener` calls,
  `dispatchEvent(new CustomEvent(...))`, AND
  `Page.getLayoutMetrics`, and dies on the `clip` parameter
  of `Page.captureScreenshot` (Playwright always sends it).
  The next named gap is `clip` (M26). M25 is DONE on Gate 2
  (raw-WS smoke `cdp-layout-metrics.mjs`, exit 0) + 6 Rust
  tests — see `docs/LAYOUT_METRICS_EVALUATION.md` §4.
- **M26 update — Playwright `page.screenshot()` retried
  again (Gate 1 M26, same `playwright-screenshot-mo.mjs`):
  HIJAU, exit 0: `{"ok":true,"screenshotBytes":13754,
  "title":"Veyra MO Fixture"}`, "screenshot 13754 bytes,
  PNG magic OK". The FIRST green Playwright screenshot in
  Veyra's history. The blocker chain M23 → M24 → M25 → M26
  is closed: `MutationObserver`, `window.addEventListener`,
  `Page.getLayoutMetrics`, `clip`. M26 is DONE on Gate 2
  (raw-WS smoke `cdp-screenshot-clip.mjs`, exit 0, IHDR
  100×100) + 11 Rust tests — see
  `docs/SCREENSHOT_CLIP_EVALUATION.md` §4.
- **M27 update — Playwright DOM Gate 1
  (`playwright-dom-mo.mjs`): RED, `elementHandle.textContent:
  TypeError: not a callable function (<devtools>:1:52)` at
  injected-script line 8208 (`element.dispatchEvent(markEvent)`
  inside `markTargetElements`). NOT a DOM-domain error —
  `page.$('#target')` now RETURNS a handle (in the
  post-stack-fix baseline it returned null; M27 fixed that
  via `subtype: "node"`), and the failure is Playwright's
  `_markAsTargetElement`, which runs before EVERY
  ElementHandle action and calls node `dispatchEvent`
  (undefined — M24 implemented `window.dispatchEvent`
  only; confirmed by raw CDP: `typeof
  document.getElementById('t').dispatchEvent` =
  `"undefined"`). `$$`, `waitForSelector`, `locator`,
  `boundingBox` are not reached yet (the script aborts at
  `textContent`) — all of them also pass through
  `_markAsTargetElement`, so this ONE missing API blocks the
  whole gate. The next named gap is **node `dispatchEvent`**.
  M27 is DONE on Gate 2 (raw-WS smoke `cdp-dom.mjs`, exit
  0) + 15 Rust tests — see `docs/DOM_EVALUATION.md` §5.
- **M28 update — Playwright DOM Gate 1
  (`playwright-dom-mo.mjs`): RED, `elementHandle.textContent:
  ReferenceError: Node is not defined` — the dispatchEvent
  blocker is gone; the next named gap is the global `Node`
  constructor. M28 is DONE on Gate 2 (raw-WS smoke
  `cdp-node-dispatch.mjs`, exit 0) + 12 Rust tests — see
  `docs/NODE_DISPATCH_EVALUATION.md` §5.
- **M29 update — Playwright DOM Gate 1
  (`playwright-dom-mo.mjs`): HANG at `textContent()` —
  NOT red: `$` returns a handle, then `textContent()`
  never returns (timeout 90 s, output 0 bytes, CPU idle).
  Root cause proven by parent with a raw-CDP probe: CDP
  `Runtime.callFunctionOn` / `Runtime.evaluate` IGNORE
  `returnByValue: true` for object results (primitives
  carry `value`, objects carry only `objectId`);
  Playwright reads `remoteObject.value` → `undefined` →
  polls forever. M29 is DONE on Gate 2 (raw-WS smoke
  `cdp-node-global.mjs`, exit 0) + 12 Rust tests — see
  `docs/NODE_GLOBAL_EVALUATION.md` §5.
- **M30 update — Playwright DOM Gate 1
  (`playwright-dom-mo.mjs`): NO LONGER HANGS — `$ +
  textContent OK`, then RED at the next step: `$$ li:
  expected 3, got 0`. Root cause proven with raw-CDP
  probes: `Runtime.getProperties` returns NO `enumerable`
  field (M27 deviation), and Playwright's CDP
  `getProperties` skips every property with
  `!property.enumerable` — so the array handle yields 0
  element handles. The next named gap is **`enumerable`
  in `Runtime.getProperties`** (candidate M31). M30 is
  DONE on Gate 2 (raw-WS smoke `cdp-return-by-value.mjs`,
  exit 0, `{"ok":true}`) + 9 Rust tests — see
  `docs/RETURN_BY_VALUE_EVALUATION.md` §5.
- **M31 update — Playwright DOM Gate 1
  (`playwright-dom-mo.mjs`): `$$` IS GREEN — `$ +
  textContent OK`, `$$ count OK` — then RED at the next
  step: `page.waitForSelector('#late')` times out after
  5 s. Root cause proven with a raw-CDP probe: the CDP
  server never ticks JS timers (`Engine::tick_js` exists
  but nothing in `veyra-devtools` calls it), so the
  fixture's `setTimeout(300)` never fires and `#late`
  never enters the DOM (still absent after 1,500 ms of
  wall-clock waiting). `requestAnimationFrame` is also
  `undefined` (a separate gap — it blocks `waitForFunction`
  rAF polling, not this `waitForSelector`, which uses
  driver-side backoff). The next named gap is **ticking
  JS timers while a CDP client waits** (candidate M32).
  M31 is DONE on Gate 2 (raw-WS smoke
  `cdp-get-properties-enumerable.mjs`, exit 0,
  `{"ok":true}`) + 7 new Rust tests + 2 unit tests — see
  `docs/GET_PROPERTIES_ENUMERABLE_EVALUATION.md` §5.
- **M32 update — Playwright DOM Gate 1
  (`playwright-dom-mo.mjs`): ADVANCED ONE SUB-STEP, NOT
  YET GREEN — `$ + textContent OK`, `$$ count OK`, and
  `#late` now EXISTS (12× "locator resolved to hidden
  `<div id="late">Late text</div>") — the timer tick
  works. But `page.waitForSelector('#late')` STILL times
  out after 5 s. Root cause proven with a raw-CDP probe:
  **`Node.isConnected` does not exist** (`typeof` →
  `"undefined"`) — Playwright's `elementState` checks
  `!element.isConnected` BEFORE `computeBox` and returns
  `error:notconnected`, which the driver logs as "hidden"
  and retries until timeout. This corrects the M31 §5
  analysis (visibility was judged "not a second blocker"
  from `computeBox` alone — the `isConnected` guard runs
  first). The next named gap is **`Node.isConnected`**
  (candidate M33). M32 is DONE on Gate 2 (raw-WS smoke
  `cdp-timer-tick.mjs`, exit 0, `{"ok":true}`) + 4 new
  Rust tests — see `docs/TIMER_TICK_EVALUATION.md` §4.
  (Whether M32 counts as DONE while `waitForSelector`
  is still red on the new gap is the parent's call —
  the timer mechanism itself is proven.)
- **M33 update — Playwright DOM Gate 1
  (`playwright-dom-mo.mjs`): ADVANCED TWO SUB-STEPS —
  `$ + textContent OK`, `$$ count OK`,
  **`waitForSelector OK`**, **`locator textContent OK`**,
  then `FAIL boundingBox: expected a box, got null`.
  `Node.isConnected` (parent-chain walk, read-only
  accessor on the node prototype) removes the
  `error:notconnected` guard. The boundingBox failure is
  NOT an M33 miss: with `DEBUG=pw:protocol` the log shows
  the driver calling `DOM.getBoxModel` with objectId
  `"20"` AFTER releasing that same id itself — Veyra
  answers `-32602 "Could not find object with given id"`
  because `DOM.resolveNode` returns a STABLE objectId per
  node (wrapper cache) while Chrome mints a fresh id per
  resolve; releasing one temporary handle kills the live
  `target` handle. The next named gap is **CDP objectId
  freshness** (candidate M34). Two plan-§2.3 corrections:
  `Frame.waitForSelector` never checks "stable" (it calls
  `elementState(node, "visible")` directly — the rAF /
  `performance.now()` / `getBoundingClientRect()` stability
  check lives on the actionability path, not
  `waitForSelector`), and `locator.textContent()` reads
  `element.textContent` directly, not via `elementText()`
  / `instanceof HTMLInputElement`. M33 is DONE on Gate 2
  (raw-WS smoke `cdp-node-isconnected.mjs`, exit 0,
  `{"ok":true}`) + 8 new Rust tests — see
  `docs/NODE_IS_CONNECTED_EVALUATION.md` §5.
- **M34 update — Playwright DOM Gate 1
  (`playwright-dom-mo.mjs`): GREEN, ALL SIX STEPS — the
  first green Playwright DOM gate in Veyra's history.**
  `$ + textContent OK`, `$$ count OK`,
  `waitForSelector OK`, `locator textContent OK`,
  `boundingBox OK: {"x":0,"y":0,"width":200,"height":100}`,
  `hidden boundingBox null OK`,
  `{"ok":true,"text":"Target text","liCount":3,"lateText":"Late text","box":{"x":0,"y":0,"width":200,"height":100},"hiddenBox":null}`,
  exit 0. The fix: `DOM.resolveNode` now mints a FRESH
  objectId per resolve (`object_id_for_node` in
  `crates/veyra-js/src/runtime.rs`, the `boa_to_host`
  pattern — same wrapper, fresh `__obj_{fresh}` key), so
  the driver releasing a temporary handle no longer kills
  the live `target` handle. The "lanjut sampai gate
  hijau" chain (El, 20:07 WIB) is CLOSED at M34. M34 is
  DONE on Gate 2 (raw-WS smoke `cdp-objectid-fresh.mjs`,
  exit 0, `{"ok":true}`) + 1 new Rust test
  (`dom_resolve_node_fresh_ids`, which FAILED before the
  fix, `"2" vs "2"`) — see
  `docs/OBJECTID_FRESH_EVALUATION.md` §5.
- **M35 update — Playwright stability Gate 1
  (`playwright-stable.mjs`): RED,
  `elementHandle.waitForElementState: TypeError: not a
  callable function`. NOT an rAF / performance / rect
  miss: the driver's `_checkElementIsStable` calls
  `retarget()`, which calls `element.matches()` (undefined
  in Veyra) before `closest()` (also undefined). A
  page-side polyfill probe proves those two are the ONLY
  blockers — with them, the whole gate is green
  (`{"ok":true}`, rect 200×100, numeric rAF timestamp,
  `performance.now()` increasing). The M35 APIs themselves
  are proven by Gate 2 (raw-WS smoke `cdp-raf-rect.mjs`,
  exit 0, `{"ok":true}`) + 13 new Rust tests. The next
  named gap is **`Element.matches` + `Element.closest`**
  (minimal fix, candidate M36) — see
  `docs/RAF_RECT_EVALUATION.md` §5.2/§8. The DOM Gate 1
  (`playwright-dom-mo.mjs`) stays GREEN as a regression.
- **M36 update — Playwright stability Gate 1
  (`playwright-stable.mjs`): GREEN, `{"ok":true}`, exit 0
  — the first green stability gate in Veyra's history
  (`waitForElementState('stable')` resolves, rect
  200×100, numeric rAF timestamp, `performance.now()`
  increasing). `Element.matches` + `Element.closest`
  are built natively on the Element prototype over the
  `querySelector` selector engine (invalid selector =
  `SyntaxError`, never a silent `false`); proven by 8
  new Rust tests (`matches_closest.rs`, incl. every
  `retarget` selector string verbatim) + raw-CDP Gate 2
  `cdp-matches-closest.mjs` (exit 0, `{"ok":true}`). The
  next named gap for a FULL click is the **Input domain**
  (`Input.dispatchMouseEvent` etc.) — see
  `docs/MATCHES_CLOSEST_EVALUATION.md` §8. The DOM Gate 1
  (`playwright-dom-mo.mjs`) stays GREEN as a regression.
- **Screenshot content** — Rust test
  `screenshot_content_via_raw_cdp`
  (`tests/integration.rs`): navigates the blank tab to
  a local fixture over raw CDP, calls
  `Page.captureScreenshot` directly over the page
  WebSocket, decodes the PNG, asserts 800×600, more
  than one distinct color, `#FF4136` and `#5B8CFF`
  present, exact pixels (50,50) red and (400,300) blue.
  Passes.
- **Puppeteer-core 25.16.0** — full flow was GREEN in
  Fase 0/2 (connect → newPage → goto → evaluate 1+1 →
  evaluate title → screenshot 12,370 bytes → close),
  but puppeteer is NO LONGER a Fase 3 gate (El's
  decision 2026-11-08 03:33 WIB). The flow result is
  retained here as evidence, not as a gate.

## 5. Latency (measured, median of 7)

Release binary (`target/release/veyra`), bench
`tests/client/latency-bench.mjs` (Playwright for
evaluate, Node's built-in WebSocket for raw
`Page.captureScreenshot`; 7 server starts; evaluate
and screenshot = 49 round-trips each across the 7
starts). Same numbers in `BENCHMARKS.md`.

| Measurement | Median | Notes |
|---|---|---|
| Server startup (spawn → first `/json/version` 200) | **14.29 ms** | 7 starts: 185.36, 16.73, 12.91, 14.29, 15.76, 12.90, 13.05 — the first is a cold-start outlier (cold binary + first engine init) |
| Evaluate round-trip (`page.evaluate('1+1')` via Playwright) | **2.30 ms** | 49 samples, range 1.79–31.03 ms — the 13–31 ms samples are first-evaluate-per-page outliers (Playwright's first evaluate on a fresh page does extra work); steady state ≈ 2.0–2.6 ms |
| Screenshot round-trip (raw `Page.captureScreenshot`, PNG 800×600) | **28.64 ms** | 49 samples, range 25.84–79.72 ms — dominated by PNG rasterization of the 800×600 fixture |

## 6. Tests (Fase 3)

- `cargo test --offline`: **478 passed, 0 failed**
  (M20 baseline 458 + 20 new: devtools 5 unit + 12
  integration, css media 2, resource base64 round-trip 1).
- `cargo test --offline --features real-text`:
  **498 passed, 0 failed** (478 + 20).
- `cargo test --offline --no-default-features -p
  veyra-engine-api -p veyra-js -p veyra-layout`:
  **171 passed, 0 failed**.
- `cargo test --offline --features real-text -p
  veyra-paint`: **40/40**.
- `cargo test --offline -p veyra-devtools`: **5 unit +
  12 integration, all green** (parallel, run 3×).
- `cargo build`: **0 warnings**.
  `cargo build --features real-text -p veyra-cli`:
  **0 warnings**.
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback): **2000 iterations, 0 panics** (slowest
  iteration 77,856 µs, #1890).
- Manual smoke (release binary, port 9222):
  `veyra devtools` starts and prints the loopback
  address + ws/version/list URLs;
  `curl /json/version` returns real values (no
  V8/WebKit keys); `curl /json/list` lists the browser
  + blank page targets; a raw WebSocket
  `Browser.getVersion` returns a real result;
  `curl` to the machine's outward IP returns empty
  (nothing listens there — the sandbox blackholes it).

### 6.1 Flaky test found during verification (pre-existing, NOT M21)

`layout::tests::m12_probe_layouts_stay_out_of_phases`
failed ONCE in the first real-text workspace run
(`probes.layouts` read as 0). Root cause: `PROBE_LAYOUTS`
is a process-wide `static AtomicU64`, and
`reset_probe_stats()` is called by ~10 tests in the same
test binary — a parallel test can zero the counter
between this test's layout and its read. The test
passes in isolation (0.03s) and M21 changed no probe /
grid / layout logic. The full real-text suite was
re-run alone and passed 498/498. Fixing the isolation
(e.g. a mutex or thread-local counters) is out of M21's
scope; recorded here so the next flake is recognized.

## 7. Bugs found & fixed during M21

1. **`TcpListener::from_std` panicked** ("there is no
   reactor running") when called in `DevToolsServer::
   start()` — moved inside the server thread's runtime.
2. **`WebSocketStream::from_raw_socket` is async** in
   tokio-tungstenite 0.28 — awaited.
3. **`Message::Text` holds `Utf8Bytes`** in tungstenite
   0.28 — convert via `as_str().to_string()`.
4. **tokio `signal` feature needs `signal-hook-registry`**
   — fetched online; `--offline` build failed until then.
5. **`parse_boa_position` used `.leak()`** on a collected
   String — fixed to a plain owned String (no leak).
6. **`setAutoAttach` attached a duplicate session per
   call** — now idempotent per target per connection.
7. **`handle_message` extra events lacked `sessionId`
   in flat mode** — fixed with `with_session_id`
   (§2.2.8).
8. **`Target.createTarget` response raced
   `attachedToTarget`** — fixed by draining event texts
   before the response (§2.2.5).
9. **Frame id ≠ target id** — fixed to Chrome's
   invariant (§2.2.6).
10. **`resolve_object` never failed for a stale id**
    (found by the integration test): Boa's
    `JsObject::get` returns `Ok(undefined)` for a missing
    key, so `get_from_refs` returned `Some(undefined)`.
    Fixed: a ref counts as present only when it is not
    undefined (stored refs are always objects).
11. **Shutdown lost-signal race** (found by the
    parallel test run hanging): `watch::Sender::send`
    DROPS its value when no receiver exists yet, and
    `serve_async` subscribes on the server thread — a
    `shutdown()` issued right after `start()` lost the
    signal and the server ran forever. Fixed:
    `send_replace(true)` in `shutdown()` (stores
    unconditionally), same at the Ctrl-C and
    `Browser.close` sites; `run_connection` gained the
    loop-top `borrow()` check for a connection accepted
    in the same poll round as the signal. Regression
    test: `immediate_shutdown_after_start_never_hangs`
    (20 immediate start/stop cycles).
12. **`returnByValue: false` stripping removed** — it
    wrongly stripped `value` from primitives (Chrome
    keeps it for primitives; objects carry `value` only
    when the client asks for `returnByValue: true`, M30).

### 3.21 Runtime JS per tab (M41)

One `BoaRuntime` per tab (`TabJs` in the engine: runtime +
`DomRegistry` + geometry map + style snapshot + active
touches + `scripts_run` + `NetworkLog` + loader id +
network sink + `maxTouchPoints` + setup errors, keyed by
tab id in `Engine.js_runtimes`). Evaluate / callFunctionOn
/ serialize / dispatch / geometry / style / network log /
maxTouchPoints all resolve in the target tab's state; the
actor tick ticks EVERY live runtime (background-tab timers
keep firing); `Engine::close_tab` closes the tab AND drops
its `TabJs` (the single entry point — closing through
`browser_mut().close_tab` alone leaked the runtime and its
interval kept firing). `Emulation.setTouchEmulationEnabled`
now takes the session target (it used to write the
engine-global count). Network events are broadcast per tab
(`take_network_events_for`). Gate 1
`playwright-multitab.mjs` GREEN (markers A/B,
maxTouchPoints 0 vs 1, click on A after B navigated → A=1
B=0, background timer A 8 → 14, tap on B leaves A at 1);
Gate 2 `cdp-multitab.mjs` GREEN (evaluate isolation,
dispatchTouchEvent to target 1 after target 2 navigated —
the exact M40 probe that silently no-op'd — now
1=(1,1,1) 2=(0,0,0), background setTimeout fires,
getResponseBody per target, closeTarget drops the tab).
Object ids are per-runtime counters starting at the same
value, so two tabs' ids can numerically coincide —
resolution is per-tab, numeric uniqueness was never a
property. See `docs/RUNTIME_PER_TAB_EVALUATION.md`.

### 3.22 Cookie/storage isolation per browser context (M42)

`Storage.getCookies` / `setCookies` / `clearCookies` per
`browserContextId` (absent → default context, unknown →
`-32602`); `Target.createBrowserContext` /
`disposeBrowserContext` / `getBrowserContexts` go through
the engine actor (the server no longer mints ids locally);
`Target.createTarget` validation moved to the actor (single
choke point). `createBrowserContext` with a non-empty
`proxyServer` → `-32602` (proxy out of scope; the error is
honest). `setCookies` with `url` derives domain/path/secure
from the url (accompanying domain/path ignored — the plan's
§3.7 "url+domain is an error" was wrong, verified from the
Playwright driver source: `toChromiumCookie` forwards `url`
together with the derived domain/path); neither url nor
domain is still an error. `expires: 0` deletes the cookie
(the driver implements filtered `clearCookies` by expiring
cookies). `Network.setBypassServiceWorker` is armed as a
vacuous accept (same class as `Browser.setDownloadBehavior`):
Playwright sends it during session init for its internal
storage-state page; Veyra has no service workers, so bypass
is vacuously true. Dispose ordering: `handle_message` drains
pending broadcast events before the
`Target.disposeBrowserContext` reply — the same pattern as
`createTarget` and the same ordering Chrome sends —
because Playwright's `context.close()` resolves on the
reply and a page is only marked closed once
`detachedFromTarget` has been processed (`page.isClosed()`
stayed `false` + no `close` event when the event arrived
41 ms after the reply; `page.close()` via `closeTarget`
flipped the flag). Gate 1 `playwright-contexts.mjs` GREEN
(echo isolation A/B/default, `cookies()` isolation,
`addCookies` isolation, `clearCookies` isolation,
cookies-only `storageState`, context close); Gate 2
`cdp-contexts.mjs` GREEN (create, navigate isolation,
`setCookies` url isolation, `expires: 0` delete, proxy
error, unknown-context error, dispose). `storageState()`
read on a visited context cannot succeed in M42 (the driver
goes through `visitOrigins` + `StorageScript` reading
`window.localStorage`, which does not exist; the gate proves
the honest subset on a fresh context). See
`docs/CONTEXT_ISOLATION_EVALUATION.md`.

## 8. Deviations from the plan

1. Log-driven scope expansion: `Network` / `Log` /
   `Audits` / `Performance` / `WebMCP` `enable/disable`
   accepted (plan: -32601) — the clients' `newPage`
   requires them to succeed; accept-only, no events.
2. `Page.addScriptToEvaluateOnNewDocument` implemented
   for real (plan: follow-up) — the log demanded it.
3. `Page.createIsolatedWorld` returns the main world's
   context id (plan: follow-up) — NOT isolated, with a
   real `executionContextCreated` event (Playwright
   keys the utility world on it).
4. `Emulation.setDeviceMetricsOverride` implemented as
   an honest `Engine::resize` mapping (the plan's
   predicted caveat).
5. `Emulation.setEmulatedMedia`: `prefers-color-scheme`
   + `prefers-reduced-motion` implemented FOR REAL in
   the media evaluator (new engine behaviour, §3.2) —
   the plan did not foresee real clients requiring it.
6. `Target.setAutoAttach` flat mode confirmed by the
   log (the plan's known risk); `waitForDebuggerOnStart`
   accepted, never paused.
7. `TargetInfo.browserContextId` added (`"default"` for
   pages) — Playwright detaches targets without it.
8. Frame id == target id (Chrome invariant).
9. `Target.createTarget`: event drain before the
   response (Playwright reads the page synchronously).
10. `Runtime.callFunctionOn` implemented for real (not
    in the plan's method list) + real `objectId`s (the
    plan said NO `objectId` — changed because Boa
    already issues real, resolvable ids).
11. `Runtime.consoleAPICalled` WIRED via console diff
    (plan: only if no polling hack — diff-based, no
    polling).
12. `/json/version/` trailing slash accepted.
13. `Browser.close`: puppeteer sends it (server shuts
    down); Playwright `connectOverCDP` close only
    disconnects (server stays up — correct, not a bug).
14. **Scope change 2026-11-08 03:33 WIB (El): Puppeteer
    REMOVED as a test target.** The puppeteer test and
    dependency are deleted; Playwright-core 1.65.0 is
    the sole Fase 3 client gate; screenshot content is
    verified by the Rust raw-CDP test; the Fase 0
    puppeteer handshake log is retained here as
    evidence. The latency bench was rewritten from
    puppeteer to Playwright + raw WebSocket (numbers in
    §5 are from the rewritten bench).
15. The shutdown lost-signal race (§7.11) and the
    stale-objectId fix (§7.10) were not in the plan —
    both found by the Fase 3 tests themselves.

## 9. Security

- Bind `127.0.0.1` ONLY — asserted in the test via
  `local_addr().ip().is_loopback()` (plus a loopback
  connect check). The outward-IP connect check was
  REMOVED as a proof: in this sandbox the network layer
  accepts the TCP handshake to the outward IP but never
  delivers the traffic (curl to it returns empty), so a
  "connect succeeds" there says nothing about the
  listener. The bound address is the proof.
- Opt-in: off by default, NO listener exists when
  DevTools is off.
- No auth token in M21 (loopback + opt-in is the spec's
  control). Follow-up: token auth and/or TLS on the
  DevTools port for shared machines.
- No fake success anywhere: unsupported method → -32601;
  unimplemented param → error, never silently ignored
  (except the documented accept-and-ignore cases where
  the parameter has no engine meaning AND the call's
  postcondition holds vacuously: `worldName`,
  `deviceScaleFactor: 1`, screen-geometry extras,
  `userGesture`, `grantUniveralAccess` — each recorded
  where it is implemented).
- No `unsafe` in the new crate. One new shipped
  dependency only: `tokio-tungstenite` 0.28.0 (decided,
  ENGINE_DECISIONS §7). Test-only: `playwright-core`
  1.65.0 (not shipped).

## 10. What M21 did NOT implement

See §3.5 (Method-not-found) and §3.6 (follow-ups).
In particular: no DOM / Network / Input / Fetch /
Accessibility domains; no real isolated worlds; no
object previews / `Runtime.getProperties`; no
`MutationObserver` (blocks Playwright screenshot);
no `Page.getLayoutMetrics`; no downloads; no auth
token; no TLS on the DevTools port; no
`veyra devtools --url`; no headless shell; no
multi-process targets; no WebSocket compression.
Coverage work (§16.10: calc, sticky, scrolling,
overflow-wrap, tables, grid-areas, RTL/bidi, …)
remains the next product decision after M21, not an
M21 fix. Shells (Android/GTK) remain blocked on
environment.
