# Veyra Milestone 21 — DevTools: CDP Server (Phase 6, first milestone)

Status: DONE (2026-11-08). El: "Gas M21 — DevTools (CDP server)",
2026-11-08 01:32 WIB. Scope change 2026-11-08 03:33 WIB (El):
Puppeteer REMOVED as a test target — Playwright-core 1.65.0
is the sole Fase 3 client gate; screenshot content is
verified by a Rust raw-CDP test; the Fase 0 puppeteer
handshake log is retained as evidence in
`docs/DEVTOOLS_EVALUATION.md`.
Baseline: 458/458 tests (M20), real-text workspace 478/478,
no-default 171/171, build 0 warnings.
Final: `cargo test --offline` 478/478; real-text workspace
498/498; no-default 171/171; real-text paint 40/40;
`cargo test -p veyra-devtools` 5 unit + 12 integration,
all green (parallel, 3×); `cargo build` 0 warnings;
`cargo build --features real-text -p veyra-cli` 0 warnings;
`veyra layout-fuzz --iterations 2000` (release, Fallback)
0 panics. Latency (release, median of 7): startup
14.29 ms, evaluate 2.30 ms, screenshot 28.64 ms.
Full results + deviations in `docs/DEVTOOLS_EVALUATION.md`.
Goal: a real, working CDP server — Playwright
`connectOverCDP` can open a page, navigate, evaluate JS,
and the screenshot path is proven by a Rust raw-CDP
`Page.captureScreenshot` + pixel check. This is Phase 6's
FIRST milestone, not the whole phase (ENGINE_DECISIONS §10
risk 4: CDP compat is a long tail, months of conformance
work — M21 builds the server + the four domains the exit
criteria needs, and proves it against a REAL client).

**SCOPE CHANGE (El's decision, 2026-11-08 03:33 WIB):
Puppeteer is REMOVED as a test target — Playwright is
dominant, Playwright-core is the SOLE Fase 3 client gate.**
`puppeteer-test.mjs` and the `puppeteer-core` dependency
were deleted (package.json + package-lock + node_modules).
The Fase 0 puppeteer handshake log is NOT deleted: it
stays in `docs/DEVTOOLS_EVALUATION.md` as evidence (it
proved `Target.setAutoAttach` is used by real clients,
which put it in M21's scope). The CDP-vs-BiDi decision
still awaits El — M21 CDP continues as planned until
instructed otherwise.

## Decisions already recorded (do not re-decide)

- ENGINE_DECISIONS §7: transport `tokio-tungstenite` +
  `tokio` HTTP for `/json/version` and `/json/list`. The
  protocol implementation (domains, dispatch, session
  multiplexing) is Veyra code. Protocol types: hand-written
  `serde` structs, `browser_protocol.json` as REFERENCE
  only. Implement a domain only when the engine feature
  behind it exists. Unsupported commands return the
  standard `Method not found` error (-32601), never fake
  success. Integration target: Playwright `connectOverCDP`
  (sole Fase 3 client gate since the 2026-11-08 03:33 WIB
  scope change — puppeteer-core was a Fase 0 capture
  client only, and is no longer a test target). Full
  compatibility is NOT claimed.
- §5: `reqwest` is acceptable for the DevTools server's
  own HTTP endpoints — but tokio + hyper are already in
  the tree; use them, do not add reqwest.
- ROADMAP Phase 6 exit: Playwright `connectOverCDP` can
  open a page, navigate, evaluate JS, and the screenshot
  path is proven by a raw-CDP `Page.captureScreenshot` +
  pixel check; documented gaps list. That exit is M21's
  exit — for the four domains below, not for all of CDP.

## Audit findings (verified 2026-11-08 — do not re-derive, verify)

### Environment

- **Node v24.22.1 + npm 10.9.4 ARE available** in this
  sandbox — a real playwright-core integration test CAN
  run here. (Fase 0 also installed puppeteer-core 25.16.0
  and captured its handshake; it was removed as a test
  target 2026-11-08 03:33 WIB. Cargo fetches crates.io;
  npm registry reachability must still be proven by the
  `npm install` in Fase 0 — if it fails, the fallback
  in Part C applies; do NOT fake the integration test.)
- `tokio-tungstenite` is NOT in `Cargo.lock` (only
  `hyper` 1.12, `tokio` 1.54.1, `serde_json` 1.0.154).
  It must be ADDED — this is the §7-decided dependency,
  not a new unilateral choice. Pick the latest version
  compatible with tokio 1.54; record the exact version
  in the report. No other new dependencies without
  recording them.
- No `unsafe`, no new fixture changes, no old test
  expectation changes — same discipline as M11–M20.

### Engine surface the server needs (all verified present)

- `Engine::navigate` / `navigate_network` / `load_html`
  (engine-api lib.rs:621/671/717); `paint_png` /
  `composite_png` (lib.rs:1081/1179) for screenshots;
  `document_title`, `outer_html`, `text_content`;
  `run_scripts`, `tick_js`, `console_logs`,
  `script_errors`; `browser()` / `browser_mut()` →
  `CoreBrowser` with `new_tab` / `close_tab` /
  `switch_to_tab` / `tab_ids` / `active_tab`
  (veyra-core browser.rs:141–186).
- `Engine::version()` = `CARGO_PKG_VERSION`;
  `Engine::info()` = browser/engine name, version,
  branding, tagline. `Config.user_agent` defaults to
  `Veyra/{version} (Veyra Core/{version})`.
  `/json/version` can therefore be built ENTIRELY from
  real values — see the honesty rules below.
- **GAP (enabling work, part of M21): there is NO
  Engine-level "evaluate an expression and return the
  value" method.** `BoaRuntime::eval(source, filename)
  -> Result<JsValue, JsError>` exists (veyra-js
  runtime.rs:437); `Engine::run_scripts` uses the
  runtime internally. M21 must add an Engine-level
  evaluate (e.g. `Engine::evaluate_js`) that runs an
  expression in the page's context and returns the
  `JsValue`. No other Engine capability is missing for
  the four domains.
- **Engine is `!Send`** (`Rc<RefCell>` DOM, `&mut self`
  everywhere) and its network path uses `block_on` per
  fetch on an owned current-thread runtime. The server
  therefore MUST NOT move the Engine across threads and
  MUST NOT call it from inside a tokio task that runs on
  the runtime doing `block_on`. Design (fixed, not
  optional): **the Engine lives on a dedicated OS thread
  (the "engine thread") and never moves; the tokio server
  sends commands over `std::sync::mpsc` and awaits
  replies via `tokio::sync::oneshot`. Commands execute
  SERIALLY on the engine thread.** This matches the
  engine's synchronous nature — document it, do not hide
  it. One command at a time; concurrent clients queue.
- CLI is hand-rolled arg parsing (`match` on
  `args.first()`, veyra-cli main.rs:223) — `veyra
  devtools` follows the existing pattern, no arg parser
  is added.

## Fase 0 — handshake capture + dependency setup (no server yet)

F0a. `npm install puppeteer-core` (pin the version you
    install; record it) and `playwright-core` (NOT the
    `playwright` package — it downloads browsers) in
    `crates/veyra-devtools/tests/client/` (see Fase 3
    for layout). Prove the registry is reachable. If
    `npm install` fails, STOP and report — the fallback
    in Part C applies; do not proceed to fake the
    integration test with a hand-rolled client and call
    it puppeteer. (Historical note: this step ran with
    BOTH clients; puppeteer-core 25.16.0 was later
    removed as a test target per the 03:33 WIB scope
    change — only playwright-core 1.65.0 remains.)
F0b. Add `tokio-tungstenite` to the workspace. `cargo
    build --offline` must stay green (after the fetch).
F0c. **Handshake capture — the minimum method set is
    DISCOVERED, not guessed.** Build a stub WS server
    that logs every CDP method the real clients send
    (and replies -32601 to all of them), run
    `puppeteer-core` `connect()` and `playwright-core`
    `connectOverCDP` against it, and record the exact
    method list each client calls during connect +
    new-page + goto + evaluate + screenshot. That log
    DEFINES the minimum method set for Fases 1–2: every
    method the handshake uses must be implemented; the
    plan's domain list below is the floor, the log is
    the authority. (Known risk: recent puppeteer-core
    uses flat mode via `Target.setAutoAttach` instead of
    plain `attachToTarget` — if the log shows it,
    `setAutoAttach` is in scope for M21.)
F0d. Write the engine-thread actor skeleton (engine
    thread + mpsc + oneshot, no server yet) with a test
    proving an `Engine` method runs on the engine thread
    and its result returns to the caller.

## Fase 1 — server + HTTP + Browser/Target

New crate `veyra-devtools`:
- HTTP (tokio): `GET /json/version`, `GET /json/list`.
  `/json/version` fields, ALL real: `Browser` =
  `Veyra/{version}` (from `Engine::version()`),
  `Protocol-Version` = `1.3`, `User-Agent` = the
  Config user agent, `webSocketDebuggerUrl` = the real
  `ws://127.0.0.1:{port}/devtools/browser/{id}`.
  **`V8-Version` and `WebKit-Version` are OMITTED** —
  Veyra has no V8/WebKit; fabricating versions would be
  a lie. Verify the real clients tolerate the omission
  (Fase 3 proves it by connecting).
  `/json/list` = one entry per real target from
  `CoreBrowser::tab_ids()` (+ the browser target),
  each with real `id`, `type` (`page` / `browser`),
  `title` (real `document_title`), `url` (real tab
  URL), `webSocketDebuggerUrl` (real, per target).
- WebSocket (tokio-tungstenite): `/devtools/browser/{id}`
  (browser session) and `/devtools/page/{id}` (page
  sessions). JSON-RPC dispatch: `id` + `method` +
  `params` in, `id` + `result` / `error` out; unknown
  method → `-32601 Method not found` (standard message,
  never a fake result); malformed JSON → parse error
  (-32700) and the connection STAYS UP (test it).
  Session routing: `Target.attachToTarget` returns a
  `sessionId`; messages carrying `sessionId` route to
  that target's session; unknown `sessionId` → error.
  Flat mode (`Target.setAutoAttach`, if the F0 log
  shows it) routes without `sessionId`.
- Browser domain: `getVersion` (same real values as
  `/json/version`), `getTargets`, `close` (graceful
  server shutdown — the Engine handle is dropped and
  the listener stops; record the exact semantics in the
  report).
- Target domain: `getTargets`, `createTarget` (new tab
  via `CoreBrowser::new_tab`, then navigate to `params.url`
  if given), `attachToTarget` (returns `sessionId`),
  `detachFromTarget`, `closeTarget`, `setDiscoverTargets`
  (controls `Target.targetCreated` / `targetDestroyed` /
  `targetInfoChanged` events).
- Events in Fase 1: `Target.targetCreated`,
  `targetDestroyed`, `targetInfoChanged` (on tab
  create/close/navigate).

## Fase 2 — Page/Runtime + events + evaluate + CLI

- Page domain: `enable`, `navigate` (via the engine
  thread; emits `Page.loadEventFired` when the load
  completes — `navigate_network` returns after the load,
  so the event fires after the command returns; record
  this ordering honestly), `reload`, `captureScreenshot`
  (PNG via `composite_png` / `paint_png`, base64 in
  `data`; `format: "png"` only — `jpeg` → error, not a
  fake JPEG; `captureBeyondViewport` / `clip` params →
  error unless implemented, never silently ignored),
  `getFrameTree` (honest: ONE frame — the engine has no
  separate frame documents; iframes are elements),
  `bringToFront` (`switch_to_tab`).
- Runtime domain: `enable`, `evaluate` (via the new
  `Engine::evaluate_js`). CDP `RemoteObject` mapping,
  honest: primitives → `type` + `value`; `undefined` /
  `null` → `type` + `subtype` where CDP defines one;
  objects → `type: "object"`, `subtype` where known,
  `description` from Boa, NO `value` (CDP omits it for
  objects) and NO fabricated `objectId`/`preview` —
  those are follow-ups. A throwing expression → an
  `exceptionDetails` result, not a transport error.
- Events in Fase 2: `Page.loadEventFired`,
  `Runtime.executionContextCreated` (on attach) /
  `executionContextDestroyed` (on detach/close).
  `Runtime.consoleAPICalled` ONLY if it can be wired
  from `Engine::console_logs` without polling hacks —
  otherwise it is a recorded follow-up, not a faked
  event stream.
- CLI: `veyra devtools [--port 9222]` — starts the
  server with ONE blank page target (`about:blank`),
  prints the `webSocketDebuggerUrl` + `/json/version`
  URL, and blocks until Ctrl-C or `Browser.close`.
  Port flag only; no `--url` flag in M21 (follow-up).
- Security (fixed): bind `127.0.0.1` ONLY (assert
  `local_addr().ip().is_loopback()` in a test); opt-in
  — off by default, NO listener exists when disabled.
  No auth token in M21 (loopback + opt-in is the spec's
  control; record the decision and the follow-up).

## Fase 3 — real-client integration + docs + verification

- **Playwright test (real `playwright-core`,
  `connectOverCDP`) — the SOLE Fase 3 client gate:**
  `crates/veyra-devtools/tests/client/` with its own
  `package.json` (pinned version recorded in the
  report; `node_modules/` is NOT committed and NOT
  part of any deliverable). The test starts `veyra
  devtools` as a subprocess on an ephemeral port, then:
  `connectOverCDP` → `browser.newPage()` (or
  `Target.createTarget`) → `page.goto(local fixture
  URL)` → `page.evaluate('1+1')` === 2 and
  `page.evaluate('document.title')` === the fixture
  title. The fixture page is served by a tiny local
  HTTP server (Node `http`, in the test itself) —
  deterministic, no external network. (Playwright's
  `page.screenshot()` is NOT used: it needs
  `MutationObserver`, which Veyra does not implement —
  screenshot is covered by the Rust test below.)
- **Screenshot content (Rust, raw CDP — replaces the
  removed puppeteer test):** `screenshot_content_via_raw_cdp`
  in `tests/integration.rs` navigates the blank tab to a
  local fixture (tiny Rust HTTP server), calls
  `Page.captureScreenshot` directly over the page
  WebSocket, decodes the PNG with the `image` crate
  (already a workspace dep) and asserts MORE THAN ONE
  distinct color AND the fixture's expected colors
  present AND the exact pixels (50,50) red / (400,300)
  blue — a screenshot of a real render, not a blank
  image.
- **Rust tests:** `cargo test -p veyra-devtools` —
  dispatch (unknown method → -32601), `/json/version`
  shape (real values, no V8/WebKit keys),
  `/json/list` shape (real targets), session routing
  (unknown `sessionId` → error), loopback-only bind,
  malformed WS message → parse error + connection stays
  up, `Browser.close` shuts the server down,
  `Runtime.evaluate` mapping (primitives / undefined /
  null / object / throwing expression),
  `Runtime.callFunctionOn` (plain call, object-handle
  round trip, stale objectId → transport error),
  immediate shutdown after start (lost-signal race
  regression).
- **Fallback (only if Fase 0 proves npm unreachable):**
  a Rust CDP test client (tokio-tungstenite client)
  driving the same flow, PLUS a recorded gap: "real
  playwright integration NOT verified in this
  sandbox (npm unreachable)". The milestone then does
  NOT claim the Phase 6 exit. Do not present the Rust
  client as the playwright test.
- Docs: new `docs/DEVTOOLS_EVALUATION.md` (design +
  handshake log + method coverage table: implemented /
  Method-not-found / follow-up + real-client results +
  latency numbers: server startup ms, evaluate
  round-trip median ms, screenshot round-trip median
  ms — measured, median of 7), `BENCHMARKS.md`
  (same numbers, labelled), `ARCHITECTURE.md`
  (devtools crate + engine-thread actor),
  `ROADMAP.md` (M21 done; Phase 6 partial — four
  domains done, the rest follow-ups),
  `ENGINE_DECISIONS.md` §30, `COMPATIBILITY.md`
  (DevTools row: Browser/Target/Page/Runtime partial,
  the rest Method-not-found),
  `docs/M21_PLAN.md` (this file → DONE).

## Part C — verification

- `cargo test --offline`: expect 458 + new tests, 0 failed.
- `cargo test --offline --features real-text` (expect
  478 + new), `--no-default-features -p veyra-engine-api
  -p veyra-js -p veyra-layout` (expect 171+),
  `--features real-text -p veyra-paint` (expect 40),
  `cargo build` 0 warnings, `cargo build --features
  real-text -p veyra-cli` 0 warnings.
- `cargo test --offline -p veyra-devtools`: all green
  (unit + Rust integration tests above).
- Node integration test (`tests/client/`): the
  playwright-core flow is green (the sole client gate
  since the 03:33 WIB scope change), and the Rust
  `screenshot_content_via_raw_cdp` test is green.
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode as today), 0 panics — the engine is
  untouched by M21 except the evaluate addition; the
  fuzz proves it stayed untouched.
- Manual smoke (by you, recorded): `veyra devtools`
  starts, `curl http://127.0.0.1:9222/json/version`
  returns the real values, `curl .../json/list` lists
  the blank target, a `wscat`-style raw WS message
  (`Browser.getVersion`) returns a real result, and
  connecting from the machine's non-loopback IP is
  refused (or the listener is proven loopback-only by
  the test — one of the two, recorded).
- Docs listed in Fase 3, all present and accurate.

## Hard rules

- No fake success, ever: unsupported method → -32601;
  unimplemented param → error, never silently ignored;
  unimplemented domain → Method not found. No
  fabricated versions (no V8/WebKit keys), no fake
  frame tree (one frame, honestly), no fake JPEG, no
  fake object previews.
- Full CDP compatibility is NOT claimed. The method
  coverage table in `DEVTOOLS_EVALUATION.md` is the
  honest record — implemented vs Method-not-found vs
  follow-up.
- The Engine never moves across threads. Commands run
  serially on the engine thread. If a command would
  need concurrent engine access, it queues — it does
  not race.
- The server binds loopback only and starts opt-in
  only. No listener exists when DevTools is off.
- No new dependencies beyond `tokio-tungstenite`
  (decided, §7) and the Node test clients (not shipped).
  No `unsafe` in the new crate. No bench fixture change,
  no existing test expectation changed (only new tests
  added). The evaluate addition to the Engine must not
  change `run_scripts` behaviour (hash tests green).
- Measured numbers only — every latency/bench claim
  from a run you performed, median of 7.

## Out of scope / follow-ups (record, do not build)

- DOM, Network, Input, Log, Emulation, Fetch,
  Accessibility domains (all → -32601 in M21).
- `Runtime.callFunctionOn`, `Runtime.getProperties`,
  object previews / `objectId`s, `consoleAPICalled`
  (unless wired cleanly — see Fase 2),
  `Page.addScriptToEvaluateOnNewDocument`,
  `Page.captureScreenshot` jpeg/clip/beyond-viewport,
  multi-frame `getFrameTree`, auth token for the
  DevTools port, TLS on the DevTools port,
  `veyra devtools --url`, headless shell, multi-process
  targets, WebSocket compression (`permessage-deflate`).
- Coverage work (§16.10: calc, sticky, scrolling,
  overflow-wrap, tables, grid-areas, RTL/bidi, …) —
  the next product decision after M21, not an M21 fix.
- Shells (Android/GTK) — still blocked on environment.
