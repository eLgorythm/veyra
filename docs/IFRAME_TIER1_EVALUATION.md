# Iframe Tier 1 Same-Origin Evaluation (M179, chain item 23a)

## §1 Background

Item 23 split by El's pick 2026-12-09: 23a iframe Tier 1 same-origin
first, 23b shadow DOM later, document.write Tier 2 parked. Before
M179 an iframe was parsed raw-text only — no src IDL, no
contentWindow/contentDocument, no srcdoc, no nested browsing context;
frame APIs were a hard wall for Playwright/Puppeteer scripts. Plan:
`docs/M179_PLAN.md`.

## §2 Scope

IN: nested browsing context for src (same-origin/relative), srcdoc,
about:blank; child scripts run; load event; IDL src/srcdoc/name/
contentWindow/contentDocument (cross-origin contentDocument null, no
postMessage); removal discards context; BiDi getTree children +
contextCreated/Destroyed; CDP getFrameTree childFrames +
frameAttached/Navigated/Detached + executionContextCreated per frame.
OUT: painting child into the box, postMessage (23c), sandbox/allow
attributes, history traversal into frames, shadow DOM (23b).

## §3 Implementation

One child frame = its own `BoaRuntime` + own `Document` (never the
parent's `SharedDocState`), registered in a per-tab `FrameRegistry`
(`crates/veyra-js/src/runtime.rs`) shared into every runtime of the
tab so bindings in any realm resolve a frame id. Frame ids are
engine-minted from `FRAME_ID_BASE` (2<<40; worker CDP targets are
1<<40, tab ids small), monotonic, never reused; the BiDi context id
and CDP frameId of a child are both the frame id's decimal string,
its BiDi realm id `realm-{frame_id}`.

- **Engine** (`crates/veyra-engine-api/src/frames.rs`):
  `sync_frames(tab)` runs at the end of `after_js_for_in_realm`
  (after every deferred drain, document.write rewrite included), so
  initial frames load after the parent's scripts and before its
  DOMContentLoaded/load dispatch — a parent `iframe.onload` listener
  catches the load. It scans the top document and every frame
  document for iframes (nesting recurses on the next pass, loop
  bounded at 16), creates frames for new elements, reloads the same
  frame id when `src`/`srcdoc` changed, discards frames whose
  element left the tree. Load: `srcdoc` (URL `about:srcdoc`) wins
  over `src`; `src` resolves against the parent URL and fetches
  http(s) via `fetch_raw` (redirects followed, final URL kept);
  no-src/empty = `about:blank`. Child init scripts (main-realm
  registrations for the tab) and child page scripts (inline +
  external fetched individually) run, then child
  DOMContentLoaded/load, then `load` fires on the iframe element in
  the parent realm (bubbles=false). Lifecycle is recorded as
  `FrameEvent::{Created,Navigated{initial},Destroyed}` for the
  actor; navigation/tab close kills all frames first
  (`kill_frames_of_tab`, M47 release discipline). Frame timers tick
  in `tick_js`; clocks refresh with the tab.
- **Bindings** (`crates/veyra-js/src/frame_bindings.rs`):
  `HTMLIFrameElement` `src` (reflect, resolved absolute on read),
  `srcdoc`, `name`, `contentWindow`, `contentDocument`
  (same-origin only, cross-origin `null`). `contentWindow` is a
  `JsProxy` WindowProxy cached per realm for identity; traps serve
  numeric child indices, `window`/`self`/`frames`, `parent`, `top`,
  `opener` (null), `closed`, `length`, `name`, `document`,
  `location` (href get same-origin-only else SecurityError, set
  queues a frame navigation), `frameElement`; other properties
  forward to the child realm for primitives. Cross-origin whitelist
  (`window,self,location,closed,frames,length,top,opener,parent,
  blur,close,focus`); non-whitelist cross-origin get throws
  SecurityError; `postMessage` is absent (23c), not faked. Window
  members on every global: `parent`/`top`/`frames`/`length`/
  `frameElement`/`name` + indexed accessors `window[0..32]`.
  Also landed because the gate needed them honestly:
  `document.URL`/`documentURI` (per-document via the registry — a
  contentDocument wrapper minted in the parent realm answers with
  the child URL) and ChildNode `remove()`.
- **Actor** (`crates/veyra-devtools/src/actor.rs`): frame commands
  mirroring the worker variants (evaluate/callFunctionOn/locateNodes/
  disown/node-for-object/serialize/getFrames/resolveFrame/navigate/
  object-subtype/getProperties/releaseObject), `TargetEvent::Frame*`
  broadcast post-command + idle tick with per-frame console/error
  watermark diffs.
- **CDP** (`server.rs`): `Page.getFrameTree` recursive childFrames;
  `Page.frameAttached/Navigated/Detached` +
  `Runtime.executionContextCreated/Destroyed` per frame (fresh
  context id per frame navigation; initial load emits one context);
  frameAttached/context replay on `Page.enable`/`Runtime.enable`
  for pre-existing frames; `Runtime.evaluate`/`callFunctionOn`
  route by contextId; `Page.createIsolatedWorld` accepts a child
  frameId (utility world = frame main world, same deviation as the
  top frame); frame-realm objectIds are tagged `f<frame_id>:<id>`
  because Playwright's callFunctionOn sends the objectId without an
  executionContextId and per-realm refs would collide.
- **BiDi** (`dispatch.rs`): `browsingContext.getTree` children
  recursive with `parent`, `root`/`maxDepth` honored (worker targets
  no longer listed as contexts); `contextCreated/Destroyed` +
  `script.realmCreated/Destroyed` from frame events (initial
  Navigated skipped — contextCreated carried the URL; later
  navigations emit the realm destroy+create pair);
  evaluate/callFunction/locateNodes/disown/navigate route by frame
  context or `realm-{frame_id}`; `script.getRealms` lists frame
  realms; subscribe backfills frame contexts + realms.

## §4 Gate

Twin scripts, loopback fixture (main page: src same-origin iframe
with nested iframe + child script, srcdoc, about:blank, cross-origin
iframe on a second port; inline `onload` counter):

- `crates/veyra-devtools/tests/client/playwright-iframe.mjs` —
  16/16 (2 nondiscriminating + 14 discriminating): contentDocument
  read, child script ran, srcdoc, about:blank, contentWindow
  identity + `window.length`/`window[0]`/`frames`/name/src,
  cross-origin null + SecurityError, load event, nested iframe,
  `page.frames()` + `frame.evaluate`, `Page.getFrameTree`
  childFrames, src setter navigates, removal discards.
- `crates/veyra-bidi/tests/client/puppeteer-iframe-bidi.mjs` —
  16/16, same checks (frames() count/nested url instead of the raw
  getFrameTree tail).
- The T-10 nocontext twins flipped from pinning absence to asserting
  presence, 3/3 + 3/3.
- Rust: `crates/veyra-engine-api/tests/iframe_tier1.rs` 3/3
  (srcdoc load+script, blank+removal+Destroyed event, load event +
  srcdoc setter reload).
- Matrix iframe row: VERIFIED "Parsed only" → PARTIAL "Tier 1
  gate-verified M179" (md + JSON), the document.write-row shape.

## §5 Verification numbers

Builder 11-phase driver (`~/workspace/m179-logs/`, tally
`builder-verification-tally.txt`): build shas reproduced exactly
(pre-TND-fix debug `051038bd…` / release `426f8d1d…`); gate 16/16
both drivers; negctl vs M178 binary: nd1/nd2 pass, check 1 fails
both drivers; gates-prev all green (M153–M178 + cors-fetch + M120 +
M128); battery default 1945/1 (known
`m12_probe_layouts_stay_out_of_phases` flake, isolated rerun 1/1;
1943 baseline + 3 new `iframe_tier1`), realtext 1966/0, nodefault
1946/0, stub 83/0, TND 104/47 set-identical to the canonical list
(first TND run failed to compile — frame awaited/call/serialize
fns referenced js-only runtime methods; cfg-gated with stub
variants, rerun clean, binaries rebuilt debug `39c6762a…` /
release `9677734a…`, gates re-run 16/16 both), fuzz 2000/2000
slowest 1125µs, M11 style+geometry exit 0; regressions 252/252
(250 + 2 new gates); raw 17/17; Gate 3 23/23; jscompat BiDi/CDP/
both exit 0; lib veyra-js 371/371, workspace 1015/0; matrix 201
rows VERIFIED 92 (iframe row VERIFIED→PARTIAL); CDP 92 methods /
16 domains (113 strings / 21 events — frame event strings new).
Incidents: VM restart killed the driver mid-build (relaunched,
resumable); negctl driver grep read `.log` while gate FAIL lines go
to `.err` (driver fixed, phase rerun clean).

## §6 Deviations and adjudications

- **Cross-origin contentWindow shape**: minimal WindowProxy with the
  spec whitelist; `postMessage` absent (23c), `blur/close/focus`
  present as no-ops returning undefined (close does not close).
  Same-origin property forwarding marshals primitives only —
  objects/functions read as `undefined` through the proxy (use
  `contentDocument` or frame evaluate for objects). Proxy `set`
  forwards primitives; cross-origin set is ignored.
- **window.frames/length**: `frames === window`, `length` = direct
  child count, indexed accessors installed for `window[0..32]`
  (cap; the proxy trap itself is unbounded for child frames).
- **Nesting depth >1**: supported recursively (gate check 8);
  sync loop bounded at 16 passes per drain.
- **frameLocator interaction**: `page.frames()` + `frame.evaluate`
  work on both transports (gate checks 9–10). Full
  `frameLocator` click/fill (node→frame mapping in DOM domain) was
  not attempted — follow-up, not faked. `DOM.resolveNode` accepts
  frame context ids for validation but resolves in the main
  document registry.
- **Load timing**: frames load synchronously in the after-JS drain,
  i.e. after parent scripts, before parent DOMContentLoaded/load.
  The initial `about:blank` document is not exposed before the src
  load (no intermediate context events). A fetch failure loads an
  empty document at the resolved URL and still fires `load` (no
  network-error surface for frames in Tier 1). `data:` and other
  non-http(s) src schemes load blank at the URL.
- **No interception consult** for the frame document fetch or child
  external scripts (Tier 1); frame fetches do not appear in the
  Network log.
- **contentDocument wrapper identity**: minted in the accessing
  realm (wrapper cache is per-realm); `f.contentDocument ===
  f.contentDocument` holds within a realm, and child-realm
  `document` is a different wrapper for the same node.
- **History**: frame navigations do not touch session history;
  `browsingContext.traverseHistory`/close/activate/screenshot on a
  frame context keep the existing tab path and error honestly
  (`no such browsing context` / unsupported) — only navigate,
  evaluate, callFunction, locateNodes, disown route to frames.
- **BiDi contextDestroyed** carries `url: ""` and
  `userContext: "default"` (the destroyed frame's info is gone by
  drain time); frame realmCreated after a navigation likewise
  stamps `userContext: "default"`.
- **CDP loaderId** for child frames reuses the tab's current
  loader id (no per-frame loader minting in Tier 1).

## §7 Parent verdict

**PASS** (2026-12-09, parent independent verification in
`~/workspace/m179-logs-v/`, tally `parent-verification-tally.txt`).

Parent-measured: touch-forced rebuilds reproduced the builder's
final binaries exactly (debug `39c6762a…`, release `9677734a…`);
gate 16/16 both drivers (14 discriminating + nd1/nd2); negctl vs
M178 debug `92cdcced…`: nd1/nd2 pass, check 1 fails, both drivers;
gates-prev all green; battery default 1946/0, realtext 1965/1
(known `m12_probe_layouts_stay_out_of_phases` flake — builder hit
it in default, parent in realtext; isolated reruns green),
nodefault 1946/0, stub 83/0, TND 104/47 set-identical, fuzz
2000/2000, M11 exit 0; regressions 252/252; raw 17/17; Gate 3
23/23; jscompat exit 0 all paths; lib 371/371 + workspace 1015/0;
matrix 201 rows, VERIFIED 92; CDP 92 methods / 16 domains.

Parent findings (follow-ups, none blocking):
- A1: the gate scripts stop at the first failure, so the negctl
  individually proves only check 1 against the M178 binary;
  checks 2–14 are discriminating by construction (they read
  `contentDocument`/frame state that does not exist pre-M179) but
  were not each negctl-proven. Acceptable for Tier 1; a
  continue-on-failure gate mode would close this properly.
- A2: the builder's verification driver still hardcoded the
  pre-TND-fix binary shas after the rebuild; the parent build
  phase failed on the stale constants before the parent corrected
  them to the final shas (fresh rebuilds already matched the
  builder's final binaries byte-for-byte). Harness lesson: when a
  fix round rebuilds binaries, update the driver constants in the
  same step.
- A3: matrix VERIFIED 93 → 92 is an honest downgrade (iframe row
  VERIFIED "Parsed only" → PARTIAL Tier 1), not a regression —
  the row now claims less and proves more.

§6 adjudications accepted as written. Open follow-ups: 23b shadow
DOM (El pre-picked 2026-12-09 15:54 WIB, next), 23c cross-origin
postMessage + frameLocator node→frame mapping, frame paint,
sandbox/allow attributes, per-frame loaderId, frame fetch
interception/Network log.
