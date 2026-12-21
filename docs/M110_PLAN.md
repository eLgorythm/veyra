# M110 — JS `DOMContentLoaded` / `load` events to the page

## §0. Context

M80 wired the PROTOCOL side: `fire_dom_content_loaded()` (lib.rs:3174) emits the CDP `Page.lifecycleEvent` + BiDi `browsingContext.domContentLoaded`, BiDi `load` is emitted at dispatch.rs:3519, and `document.readyState` flips Loading → Interactive → Complete. The JS side was never built: **no page script can observe `DOMContentLoaded` or `load` today** — `document.addEventListener("DOMContentLoaded", …)` and `window.addEventListener("load", …)` never fire, `window.onload` never runs, `<body onload="…">` never runs, and `document.onreadystatechange` does not exist at all (zero hits in bindings.rs).

This milestone is purely in-page JS. **No driver changes, no protocol changes.** Playwright `waitForLoadState` and Puppeteer's `Navigation` already read the protocol events; nothing about them moves.

## §1. Spec (what the page must see)

- `DOMContentLoaded` dispatches at `document` after parsing (+ deferred/module scripts), **bubbles** to window. `readyState` is `"interactive"` while it runs.
- `load` dispatches at `window`, does **not** bubble. `readyState` is `"complete"` while it runs.
- `readystatechange` dispatches at `document` on **every** readyState change (→interactive, →complete).
- Order on a normal load: `readystatechange`(interactive) → `DOMContentLoaded` → `readystatechange`(complete) → `load`.
- `<body onload="…">` IS the window load handler (WHATWG: the body's `onload` IDL is the Window's event handler — setting one sets the other).

## §2. Current state (parent-verified in code)

Navigation order, BOTH paths — `navigate` (local-scheme, lib.rs:3348) and the shared `load_html_impl` tail (lib.rs:4596, used by network navigation, history traversal, and `load_html`):

1. parse → 2. `setup_js_for` → 3. `fire_dom_content_loaded()` (protocol + readyState Interactive) → 4. `load_subresources()` → 5. `run_scripts()` → 6. `set_ready_state_for_active_tab(Complete)`.

### §2.1 The ordering trap (the whole design)

A naive JS DCL dispatch at step 3 fires into an empty room — **no page listener is registered yet**, because page scripts run at step 5. So:

- **The protocol milestone at step 3 MUST NOT move** (drivers depend on it).
- The JS `DOMContentLoaded` dispatch is **deferred until after `run_scripts()`** (between steps 5 and 6).
- The JS `load` dispatch goes at step 6, after the readyState flip to Complete.
- `readystatechange` fires inside `set_ready_state_for_active_tab` itself, so the Interactive flip (step 3) fires it before the deferred DCL, and the Complete flip (step 6) fires it before the JS `load` — exactly the §1 order.

### §2.2 Seams (all exist, all verified)

- `BoaRuntime::dispatch_hashchange` (runtime.rs:2797) is the exact pattern to copy: build an `EventState`, `wrap_event`, `dispatch_event_at_window`, `drain_staging`. Engine→runtime seam: `runtime.dispatch_hashchange(…)` (lib.rs:1855).
- `dispatch_event_at_node` (events.rs:68) + `run_propagation_walk` (events.rs:92): window capture → node capture → target → bubble → window bubble last. DCL goes through this at the document node with `bubbles: true` — document listeners run at target, window listeners run in the bubble phase.
- `dispatch_event_at_window` (events.rs:137): window target phase only. `load` goes through this with `bubbles: false`.
- `on*` handlers live in the SAME vecs as `addEventListener` listeners (`window_listeners` for window, `listeners[(ptr, type)]` for nodes — bindings.rs:1529) — so dispatching the events automatically runs `window.onload` and `document.on*` with zero new machinery.
- `"load"` IS in `EVENT_HANDLER_NAMES` (bindings.rs:7252) — `body.onload` IDL exists; `sync_inline_handler` (events.rs) compiles the attribute lazily. `BoaRuntime::document_root()` (runtime.rs:1573) + `document.body` (bindings.rs:3800) exist.
- `document.onreadystatechange`: does NOT exist. `EVENT_HANDLER_NAMES` has no `readystatechange`.

### §2.3 The `<body onload>` bridge (the one genuinely new piece)

A window-dispatched `load` runs `window_listeners` only — the body's `onload` lives in the BODY node's `listeners` vec and would never fire. So `dispatch_load` must, after `dispatch_event_at_window`, find the `<body>` element and invoke **only its live `on*` entry** for `"load"` (`sync_inline_handler` first, then the ref id from `node_on_handlers` / `node_inline_handlers`, called via `call_stored_callback` with `this` = the body wrapper — the same pattern the M101 getter uses at bindings.rs:7420+).

It must invoke ONLY the on* entry — **not** the body's `addEventListener("load")` listeners (in a real browser those do NOT fire on window load; the event targets the window and does not bubble).

**Named deviation:** the spec's model is ONE handler shared between `body.onload` and `window.onload`. This milestone fires both when both are set (double-fire edge). Unifying the slots touches the M101 table machinery — named follow-up, not this milestone.

## §3. Design

### §3.1 New `BoaRuntime` methods (runtime.rs, beside `dispatch_hashchange`)

- `dispatch_dom_content_loaded(&mut self) -> bool`: `EventState::new("DOMContentLoaded", bubbles=true, cancelable=false)` → `wrap_event` → `dispatch_event_at_node(document_root, …)` → `drain_staging`.
- `dispatch_load(&mut self) -> bool`: `EventState::new("load", bubbles=false, cancelable=false)` → `wrap_event` → `dispatch_event_at_window` → §2.3 body-onload bridge → `drain_staging`.
- `dispatch_readystatechange(&mut self) -> bool`: `EventState::new("readystatechange", bubbles=false, cancelable=false)` → `wrap_event` → `dispatch_event_at_node(document_root, …)` → `drain_staging`. (Target is `document`; it does not bubble, so the walk is just the document target phase — window listeners for it do not exist and must not run.)

### §3.2 Engine call sites (lib.rs) — exactly two sequence sites

In BOTH `navigate` (~3370) and the `load_html_impl` tail (~4596), after `let _outcome = self.run_scripts();`:

```rust
self.dispatch_js_dom_content_loaded();   // NEW: deferred JS DCL
self.set_ready_state_for_active_tab(ReadyState::Complete);  // fires readystatechange(complete) — §3.3
self.dispatch_js_load();                 // NEW: JS load
```

New thin `Engine` helpers (`dispatch_js_dom_content_loaded` / `dispatch_js_load`) grab the active tab's runtime (`tab_js()` pattern, cf. lib.rs:1855) and call the BoaRuntime methods; no-op when there is no runtime (same guard shape as `set_ready_state_for_active_tab`).

### §3.3 `readystatechange` — Tier 2, inside the flip

`set_ready_state_for_active_tab` gains a `dispatch_readystatechange` call on the runtime right after `rt.set_ready_state(state)` succeeds. This is the ONLY place readyState changes, so both flips are covered and no call site can forget it. No-op when there is no runtime (the existing guard).

**`onreadystatechange` IDL:** install it on the **Document prototype only** — it is NOT in `EVENT_HANDLER_NAMES` (that table is shared across window/Document/Element; adding it there would wrongly put it on every element). A separate small install on the document proto, setter = the M101 onpopstate semantics (`node_on_handlers` keyed by (document ptr, `"readystatechange"`)). The `document.onreadystatechange` content attribute does not exist per spec — do not invent one; the IDL property alone is the deliverable.

### §3.4 Named deviations (record in §7)

1. **Page scripts read `readyState === "interactive"` while running** (Chrome classic scripts read `"loading"` during parse). Pre-existing M44/M80 deviation: the protocol DCL already fires at step 3, before scripts. Fixing it collides with the step-3 protocol DCL — leave it.
2. **Body + window `onload` both fire when both are set** (§2.3) — spec has one shared handler.
3. **Fresh `about:blank` tab fires nothing** — no navigation runs, no runtime exists until the first navigation. Out of scope.

### §3.5 NOT in scope

`pageshow` / `pagehide` (need traversal/bfcache — separate milestone). No `onDOMContentLoaded` property (does not exist per spec — do not invent one). No protocol changes. No driver changes.

## §4. Gates

### §4.1 Gate 1 — one page load per driver, data: URL fixture (M106 pattern)

Fixture (single `data:text/html` page, `display:block` buttons not needed — no clicks):

- Script in `<head>`: `document.addEventListener("DOMContentLoaded", () => { window.__dcl = document.readyState; window.__dclScriptRan = !!window.__scriptRan; })`, `window.addEventListener("load", () => { window.__load = document.readyState; })`, `window.onload = () => { window.__onload = true; }`, `document.onreadystatechange = () => { (window.__rs = window.__rs || []).push(document.readyState); }`, and a body script setting `window.__scriptRan = true`.
- `<body onload="window.__bodyOnload = true">`.
- After load settles, evaluate and assert (7 assertions):
  1. `__dcl === "interactive"`;
  2. `__dclScriptRan === true` (DCL fired AFTER scripts ran — the ordering-trap proof);
  3. `__load === "complete"`;
  4. `__onload === true`;
  5. `__bodyOnload === true`;
  6. `__rs` deep-equals `["interactive", "complete"]` in order;
  7. `document.readyState === "complete"` after load.
- Both drivers: `puppeteer-domcontentloaded-load-bidi.mjs` (BiDi) + `playwright-domcontentloaded-load.mjs` (CDP). Exit 0, all OK-lines.

### §4.2 Engine unit tests — `domcontentloaded_load.rs`

- DCL dispatch at document: document listener + window bubble listener both fire; `event.target` is the document.
- Load dispatch at window: window listeners + `window.onload` fire; a document `load` listener does NOT fire; a body `addEventListener("load")` does NOT fire.
- Body `onload` (attribute + IDL) fires on load dispatch, with `this` = the body element.
- `readystatechange` fires on both flips with the new value readable inside the handler.
- DCL `event.bubbles === true`, load `event.bubbles === false`.

### §4.3 Full battery + regressions + raw + gate3 + probes (parent-verified, as usual)

Expected deltas: battery phases each +N for the new engine tests only (count them — cross-check must move by exactly 3×N over M109's 4669); regressions 121 + 2 new gate scripts; raw/gate3 unchanged (no new raw runs, no protocol change).

## §5. Risks

- **The trap, again:** if the JS DCL dispatch lands at step 3 instead of after `run_scripts()`, every gate assertion about listener registration silently passes zero handlers — the `__dclScriptRan` assertion (gate 2) is the discriminator. Do not "fix" it by moving the protocol DCL.
- `dispatch_event_at_node` runs the window CAPTURE phase first: a page `window.addEventListener("DOMContentLoaded", …, {capture: true})` would run before the document target phase — that is spec-correct (capture), not a bug.
- `run_scripts` runs once per document (`scripts_run` guard, lib.rs:2079) — the deferred dispatch must sit OUTSIDE that guard (it runs even when scripts are disabled / there are no scripts; a scriptless page still fires DCL/load).
- Error staging: a throwing DCL/load listener must land in `errors_staging` (M96) like every other dispatch — `call_stored_callback` already does this; verify in a unit test, do not build a second path.
