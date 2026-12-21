# M111 PLAN — Runtime-per-sandbox: a truly separate Boa global per sandbox

## §0. Goal

Close the M107 honest deviation: sandboxed realms share the tab's single
Boa global today — a named alias, not a realm. After M111, every sandbox
has its own Boa `Context` (its own global object), while all realms of a
tab share ONE document. `window.foo = 1` in sandbox `"x"` is invisible
in the main realm and vice versa; `document.title`, the node tree, and
DOM mutations are the same from every realm.

This is the biggest engine change in the M108–M111 chain: it splits
`HostState` into shared document state and per-realm JS state, and it
threads a realm parameter through the BiDi actor into the engine. The
compiler is the checklist for the split — every moved field access
fails to compile until it is fixed — and the battery + M11 hashes are
the safety net (the split must not change style/geometry behavior).

## §1. Audit facts (parent-verified, 2026-11-21)

### §1.1 One runtime per tab today

- `TabJs.runtime: Option<BoaRuntime>` (`lib.rs:160`) — one Boa
  `Context` = one global per tab. `BoaRuntime::new(doc)`
  (`runtime.rs:1593`) builds a fresh `HostState` from the document,
  a fresh `Context`, installs globals, and returns the runtime.
- `BoaRuntime { context, module_loader, state: Rc<RefCell<HostState>>,
  console_logs, script_errors }` (`runtime.rs:1200`).
- `setup_js_for` (`lib.rs:1096`) builds the runtime and installs the
  engine hooks via setters (`set_fetch_hook`, `set_layout_hook`,
  `set_style_hook`, `set_image_hook`, `set_hit_test_hook`,
  `set_scroll_hook`, `set_storage_hook`, `set_idb_hook`,
  `set_module_fetch_hook`, `runtime.rs:1354-1443`, plus
  `set_max_touch_points` / `set_history_length` / `set_history_state`).

### §1.2 `HostState` mixes two kinds of state (runtime.rs:877)

DOM truth that MUST be one per document:

- `document_root`, `document_url`, `ready_state`, `input_state`,
  `select_state`, `mutated`, `active_element`, `scroll_maps`
  (already `Rc`), `canvas_surfaces` + `canvas_bitmaps_dirty`,
  `history_state` / `history_length` /
  `history_scroll_restoration_manual` / `history_actions` /
  `submit_actions` / `navigate_actions`, `viewport` /
  `max_touch_points` (`Cell`s), `time_origin` /
  `time_origin_epoch_ms` (immutable after creation), and ALL hooks
  (`image_hook`, `layout_hook`, `style_hook`, `hit_test_hook`,
  `scroll_hook`, `fetch_hook`, `module_fetch_hook`, `storage_hook`,
  `idb_hook` — `Rc` closures over engine state, realm-independent).

Per-`Context` JS state that MUST NOT be shared:

- `refs: Option<JsObject>` — the `__veyra_refs` root, a property of
  THE global object. `wrapper_cache` (node pointer → ref id into
  that realm's refs). `listeners` / `window_listeners` /
  `window_on_handlers` / `node_on_handlers` /
  `node_inline_handlers` (all hold ref ids). `timers` /
  `raf_callbacks` / `observers` / `intersection_observers` /
  `ws_poll` (all hold callback refs). `console_staging` /
  `errors_staging`, `next_ref_id` / `next_timer_id` /
  `next_raf_id` / `next_observer_id` / `next_intersection_id`,
  `host_jobs_run`, `selection`. `module_loader` (per-realm module
  cache). `max_script_bytes` (copied value).

Proof the coupling is real: `wrap_node` (`bindings.rs:1029`)
looks the wrapper up by node pointer in `wrapper_cache`, then
fetches `__node_{id}` from THAT realm's `__veyra_refs`. A shared
`HostState` across two `Context`s would make realm B fetch realm
A's wrapper objects — wrong object at best, Boa heap misuse at
worst. And `release_document` (`runtime.rs:1475`) does
`*state = HostState::default()` — sharing one `HostState` `Rc`
across runtimes would let one runtime's release nuke the other's
state. The split must be structural, not a shared `Rc`.

### §1.3 The sandbox name never reaches the engine

- `SandboxRegistry` (`server.rs:137`) maps `(tab, name) → realm id`
  (`realm-<tab>-<n>`); it survives navigation (M107: same ids, new
  origin). `parse_script_target` (`dispatch.rs:540`) returns ONLY
  the tab id; `target_sandbox` (`dispatch.rs:601`) parses the name
  but it is used ONLY for learning/registry. The `script_evaluate`
  path (`dispatch.rs:2105`) calls
  `state.actor.evaluate(target_id, expression, ...)` — the sandbox
  is never passed. The comment at `dispatch.rs:528` says it plainly:
  the sandbox is "a named alias onto the tab's [runtime]".
- `EngineActor::evaluate(target_id, ...)` (`actor.rs:1053`) →
  `EngineCommand::Evaluate` (`actor.rs:1917`) → the engine thread
  calls `engine.evaluate_js_awaited(expression, await_wait)`
  (`actor.rs:3072`) → `Engine::evaluate_js_awaited` →
  `tab_js().runtime.eval_awaited`. Same shape for `call_function_on`
  (`actor.rs:1070` → `EngineCommand::CallFunctionOn`, `actor.rs:1979`
  → `call_function_on_tab`, `actor.rs:3135`).
- Object handles are `JsValue::Object(JsObjectId)` — ref ids into
  `__veyra_refs`. `resolve_object` (`runtime.rs:2100`) errors
  honestly on a missing id (`"Could not find object with given id"`),
  so once refs are per-realm, a main-realm handle used in a sandbox
  call degrades to an honest error, never a panic. `object_exists`
  / `is_node_object` / `node_for_object_id` all go through it.
- `after_js_for` (`lib.rs:1600`), `console_logs()` (`lib.rs:2189`),
  `script_errors()` (`lib.rs:2176`) all read the MAIN runtime only.
  The actor's evaluate path diffs console/errors from
  `engine.console_logs()` — a sandbox evaluate's `console.log`
  would be invisible unless the actor reads the RUNNING realm.
- `tick_js` (`lib.rs:2213`) already iterates all tabs' runtimes —
  the pattern for ticking sandbox runtimes exists.
- `run_scripts` (`lib.rs:2079`) runs init scripts filtered by tab
  id (M108) on the main runtime. Sandboxed preload scripts are
  `unsupported operation` (M108 §4.1) — the Tier 2 unlock.
- `getRealms` reads the registry; `ContextsRecreated` re-emission
  is server-side and registry-driven (M107). Neither changes.
- CDP has no realm concept: `Runtime.evaluate` targets the main
  realm. No CDP changes except the cross-driver gate assertion (§4.3).

## §2. Design

### §2.1 Split `HostState` — shared document state + per-realm JS state

Introduce `SharedDocState` (plain struct, held as
`Rc<RefCell<SharedDocState>>` by every `HostState` of the tab).
Move exactly the §1.2 "DOM truth" fields into it; the per-realm
fields stay in `HostState` with a `shared: Rc<RefCell<SharedDocState>>`
field. Access sites for moved fields go through `.shared` (the
compiler lists every one — fix them all; do not leave a moved
field accessible two ways).

- `BoaRuntime::new(doc)` builds a fresh `SharedDocState` from the
  document, then a `HostState` pointing at it.
- New `BoaRuntime::new_sandbox(shared: &Rc<RefCell<SharedDocState>>)`:
  fresh `Context` + own module loader (built with the new realm's
  own state) + `install_globals` with a fresh per-realm `HostState`
  pointing at the SAME shared doc. The sandbox global is empty
  except the installed bindings — no page globals leak in.
- `release_document` resets the per-realm `HostState` to default
  (fresh refs, empty listeners, empty timers) and drops the
  runtime's `Rc` to the shared doc. The shared doc itself survives
  while ANY runtime of the tab holds it, and is freed when the last
  one drops. ORDERING RULE (M47 discipline): in `setup_js_for`,
  release EVERY runtime of the old tab (main + all sandboxes)
  BEFORE dropping the old `TabJs`, then `force_collect` — exactly
  as the main runtime is handled today. Never release the main
  runtime while a sandbox runtime is still alive and expected to
  read the document (they die together on navigation).

### §2.2 `TabJs` gains sandbox runtimes

- `TabJs.sandbox_runtimes: HashMap<String, BoaRuntime>`, keyed by
  sandbox NAME (the realm id lives in the BiDi registry
  server-side; the engine never needs it).
- Engine method `ensure_sandbox_runtime(tab_id, name)`:
  lazy creation on first use — builds the runtime from the tab's
  main runtime shared handle (via a new `BoaRuntime` accessor or a
  `TabJs` helper; do NOT rebuild from the `Document` — the shared
  handle is the source of truth) and installs the SAME hooks as
  `setup_js_for` (factor the hook installation out of
  `setup_js_for` into a helper both paths call, or call the same
  setters — the hook closures are `Rc`s, cloning them shares the
  engine state). No document (`TabJs::new_empty`) → the honest
  "no JavaScript runtime" error, same as evaluate today.
- Navigation drops the old `TabJs`, so all sandbox runtimes die
  with it; the registry keeps the realm ids, so the next evaluate
  with the same sandbox name lazily creates a FRESH global under
  the SAME realm id — the M107 "same ids, new origin" contract,
  now with a genuinely fresh global.

### §2.3 Thread the realm through the actor

- The dispatch layer resolves the realm for every script command:
  `{context, sandbox}` → `Some(name)` (existing `target_sandbox`);
  a `realm` target `realm-<tab>-<n>` → the sandbox NAME via a new
  registry lookup (`name_by_n(tab_id, n)` — add it to
  `SandboxRegistry`; `by_n` already exists, `server.rs:160`-ish).
  A `{context}` target with no sandbox → `None` (default realm).
- `EngineActor::evaluate`, `call_function_on`, `bidi_disown`,
  `bidi_node_for_object`, `serialize_object` gain a
  `sandbox: Option<String>` parameter; the matching
  `EngineCommand` variants gain the field; the engine gains
  realm-aware methods (`evaluate_js_in_realm`,
  `evaluate_js_awaited_in_realm`, `call_function_on_in_realm`,
  …) with `None` = main realm. ALL existing call sites pass
  `None` unchanged — CDP included. `bidi_locate_nodes` takes NO
  realm parameter (context-level; node `sharedId`s are
  realm-independent — the node store lives in `TabJs`, not in a
  runtime).
- Handles are implicitly realm-scoped (per-realm refs). A handle
  from another realm used as `this`/argument resolves to the
  honest "Could not find object" error; the BiDi layer maps it to
  `no such handle` — verify the existing mapping covers this
  path (M53's `disown` mapping is the precedent); do NOT invent
  a new error code.
- The evaluate/call paths must drain the RUNNING realm: console
  and script-error diffs come from the realm runtime that ran
  (the actor's `console_new` / `errors_delivered` watermark must
  be computed against that runtime, not the main one), and the
  shared deferred actions (history / submit / navigate — now in
  `SharedDocState`) are drained exactly once per JS entry point
  via `after_js_for` reading the running runtime (shared fields
  make the drain equivalent from any runtime of the tab — state
  this invariant in a comment at the drain site).
- `tick_js` ticks every runtime of every tab (main + sandboxes).
  `await_promise_value` already pumps `drain_jobs` + `tick` on
  the runtime it runs in — with realm threading it ticks the
  right runtime automatically (M105's 30 s BiDi bound unchanged).

### §2.4 Events stay main-realm-only (named limitation)

`dispatch_dom_content_loaded` / `dispatch_load` /
`dispatch_hashchange` / `dispatch_event_at_node` walk the MAIN
runtime's listener tables only. A listener registered from a
sandbox realm is stored in that realm's tables and never
dispatched — in browsers it WOULD fire (one event, listeners
from all realms). Cross-realm dispatch needs one walk consulting
the union of the realms' tables with a shared stop-propagation
signal, and it is OUT of scope for M111 (§6 follow-up). Page
listeners — the main realm — are unaffected, and Puppeteer
registers no DOM listeners from isolated realms, so no gate
depends on it. Document the limitation in the eval §2, not in a
comment that pretends otherwise.

### §2.5 Tier 2 — sandboxed preload scripts (M108 unlock)

- `script.addPreloadScript` stops rejecting `sandbox`: the
  validation arm in `script_add_preload_script` (`dispatch.rs`)
  accepts it, and `InitScript` gains an optional sandbox. The
  engine-global storage (M108 §5 follow-up — session-scoped
  storage) stays as-is; this tier only unlocks the sandbox.
- `run_scripts`: sandboxed init scripts run in their sandbox
  runtime — created EAGERLY at navigation when such scripts exist
  for the tab (a lazy runtime would miss the navigation-time
  execution) — before the page's own scripts, in registration
  order among themselves. CDP `addScriptToEvaluateOnNewDocument`
  is unchanged (no sandbox concept).
- If Tier 2 threatens Tier 1's landing, it drops to a follow-up
  — Tier 1 (separate globals + shared DOM + realm threading) is
  the milestone; Tier 2 is not allowed to delay it.

## §3. Semantics (what the gates prove)

- WD §5.1 "get a realm": a sandbox name gets-or-creates its realm;
  absent/empty → the default realm. Target parsing already
  implements this (M107); M111 makes EXECUTION follow the name.
- Global separation: `window.foo = 1` in sandbox `"x"` is
  `undefined` in the main realm and in sandbox `"y"`; each realm's
  `globalThis` is a different object; `window` in a sandbox realm
  IS that realm's global (no page globals leak in).
- Shared DOM: `document.title`, `document.querySelector(...)`,
  and every node are the same from all realms; a mutation from a
  sandbox (`document.title = "y"`, `setAttribute`, `appendChild`)
  is visible from the main realm on the next evaluate, and vice
  versa. A node obtained in one realm resolves to the SAME BiDi
  `sharedId` in another (the node store is in `TabJs`).
- Wrapper identity: within one realm, `document.body ===
  document.body` (the per-realm `wrapper_cache` still holds);
  across realms the wrappers are DIFFERENT objects for the same
  node (correct — browsers do this).
- Timers/jobs per realm: `setTimeout` in a sandbox fires in the
  sandbox (observable via `awaitPromise` in that realm).
- Navigation: fresh sandbox globals (a `window.foo` set before
  navigation is gone after), SAME realm ids (M107 contract).
- `createRealm` (explicit) and learned sandboxes (first
  `{context, sandbox}` evaluate) behave identically — both go
  through `ensure_sandbox_runtime`.

## §4. Gates

### §4.1 Gate 1 — BiDi (Puppeteer, new `puppeteer-sandbox-realms-bidi.mjs`)

One fixture page (local HTTP server, M106/M109 pattern), 7
assertions, all on the default tab:

1. Sandbox global isolation, both directions: evaluate in sandbox
   `"iso"` sets `window.__iso = 1`; main-realm evaluate reads
   `window.__iso` as `undefined`; sandbox evaluate reads
   `window.__main` (set in the main realm) as `undefined`.
2. Two sandboxes are separate: `"iso"` and `"iso2"` do not see
   each other's globals.
3. Shared DOM: `document.title` reads the same in both realms;
   a sandbox `document.title = "from-sandbox"` is visible from
   the main realm; a node located in the main realm (via
   `locateNodes` or an element handle) resolves to the same
   `sharedId` from the sandbox realm.
4. `script.createRealm` explicit path: create sandbox `"exp"`,
   evaluate in it, isolation holds (same assertions as 1, one
   probe each way).
5. Cross-realm handle honesty: an element handle obtained in the
   main realm passed as `this`/argument to a sandbox
   `callFunction` → `no such handle` (not a wrong object, not a
   crash).
6. `awaitPromise` in a sandbox waits real time: sandbox evaluate
   of a promise resolving via `setTimeout(..., 50)` with
   `awaitPromise: true` returns the value (not the M105 fast
   error, not a hang).
7. Navigation freshness: after a second navigation, the sandbox
   global is fresh (`window.__iso` is `undefined` again) while
   the realm id is unchanged (`getRealms` lists the same
   `realm-<tab>-<n>`); the M107 second-navigation
   `waitForSelector` flow still passes (run the M107 gate as a
   regression inside this script or rely on regressions — the
   plan requires the M107 gate script to stay green in the
   regressions run, §5).

### §4.2 Gate 1 — CDP (Playwright, new `playwright-sandbox-realms.mjs`)

CDP has no sandbox: the gate proves the main realm is untouched
and cross-driver consistent — after a BiDi sandbox sets
`window.__iso = 1`, a CDP `Runtime.evaluate` reads
`window.__iso` as `undefined`, while a CDP evaluate of
`document.title` sees the sandbox's title mutation. (This is the
cross-driver proof that the DOM is shared and the globals are
not.)

### §4.3 Engine unit tests (new `crates/veyra-engine-api/tests/sandbox_realms.rs`)

1. Two runtimes, one shared doc: build main + sandbox runtime
   from one shared handle; set `document.title` via the sandbox,
   read it via the main runtime.
2. Globals isolated: `window.__x = 1` in the sandbox is
   `undefined` in the main runtime (evaluate both ways).
3. Wrapper identity: `document.body === document.body` within
   each runtime; the two runtimes' `document.body` wrappers are
   different objects (`!==` across runtimes — compare via a
   host-side pointer check or via `node_for_object_id` resolving
   both to the same node).
4. The release trap: release the main runtime's document while
   the sandbox runtime lives — the sandbox still reads the shared
   document (the split invariant; in production both die together,
   but the split must not let one release nuke the shared doc).
5. Shared `readyState` / `history.length` read the same from both
   runtimes (set via the engine setters on the main runtime, read
   from the sandbox runtime).

### §4.4 Tier 2 gate (only if Tier 2 ships)

BiDi: `addPreloadScript` with `contexts: [tab]` + `sandbox:
"pre"` runs before page scripts in the `"pre"` realm (sets a
global the page script reads as `undefined` in the main realm
but the sandbox evaluate reads as set); a second navigation
re-runs it (fresh global each load).

## §5. Verification (parent, standard)

Own builds (debug + release) → Gate 1 both drivers → engine
unit tests (`sandbox_realms` + neighbors: `inline_scope_chain`,
`inline_handlers`, `readystate`, `exceptions`, BiDi lib 81/81) →
battery → regressions (must include the M107 second-nav gate and
the M105 await gate staying green — the two highest regression
risks) → raw → Gate 3 → probes (modern 11/11 both, old probe).
Expect the battery to move by exactly the new engine-test count
and nothing else (M11 hashes must not move — the split changes
no style/geometry behavior; if a hash moves, the split broke
something real, revert and investigate, never update the hash).

## §6. Follow-ups (named, not authorized)

- Cross-realm event dispatch (§2.4): listeners registered from a
  sandbox realm never fire today. Needs one walk over the union
  of the realms' listener tables with a shared stop-propagation
  signal.
- Dedicated-worker realms: still `unsupported operation`
  (M107/M108).
- Dynamic `import()` inside a sandbox realm uses that realm's own
  module-loader cache (per-realm by construction) — module
  namespace identity across realms is unprobed.
- `window.onload` / `body.onload` unification (M110 §6) — the
  bridge still double-fires when both are set; a sandbox
  `window.onload` would be a THIRD slot under the current model,
  since `on*` slots are per-realm.
- M107 §7.5 first-use tax: first evaluate in a fresh sandbox
  realm pays a Boa `Context` + `install_globals` construction.
  Measure it in the gate log (not a gate); the alternative
  (eager creation at navigation for registered sandboxes) trades
  navigation latency for first-use latency.
- Session-scoped preload-script storage (M108 §5) — still
  engine-global.
- `script.disown` across realms: handled by the realm parameter
  (§2.3); a handle disowned in the wrong realm is `no such
  handle`, same as any cross-realm handle use.
