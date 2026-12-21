# M113 PLAN — Deferred cross-realm window dispatch (`window.dispatchEvent`)

## §0. Goal

M112 closed the node-dispatch half of the M111 deferred drain
(`dispatchEvent()` + `.click()` and every other
`dispatch_js_event` caller). The window half is still open
(M112 §6, M111 §6): `window.dispatchEvent(...)` from a sandbox
realm runs the SANDBOX's window listeners synchronously and the
MAIN realm's window listeners never run — not synchronously, not
deferred. M113 extends the drain to window dispatches, mirroring
M112 exactly: queue the dispatch, replay the full window walk in
main at the next command.

## §1. Audit facts (parent-verified, 2026-11-21)

### §1.1 The window dispatch path, and why it never drains

- `dispatch_event_at_window(ctx, state, event_state, event_obj)`
  (`crates/veyra-js/src/events.rs:203`): sets `dispatching` +
  `target_is_window`, runs `run_window_phase(..., None)` (target
  phase only — all listeners for the type, registration order),
  then `finish`. **Never queues anything.**
- Callers:
  - `window.dispatchEvent` binding (`bindings.rs:8281`) — the
    JS-reachable path from ANY realm, including sandboxes.
  - Engine-driven, main realm only: `dispatch_popstate`
    (`runtime.rs:3234`), `dispatch_hashchange` (3285),
    `dispatch_load` (3345) — plus the DCL window phase. These
    run on the MAIN runtime, so a queue guard keyed on
    `!is_document_realm` is a no-op for them (verify, §2.3).
- `PendingInlineDispatch` (`runtime.rs:1135`) is node-only:
  `{target: NodeRef, event_type, bubbles, cancelable}`.
  The drain replay (`drain_pending_inline_dispatches`,
  `lib.rs:1770`) replays each entry via
  `main.dispatch_event_for_drain(&entry.target, ...)` — node-only.
- `run_window_phase` (events.rs:240) runs ONLY `window_listeners`
  — but that table ALSO holds the window `on*` IDL handlers:
  the M101 setter replaces the old entry in `window_listeners`
  (ref id tracked in `window_on_handlers`, runtime.rs:1247-1252).
  So a drain replay through `run_window_phase` runs BOTH
  `addEventListener` and `on*` window handlers, with no extra work.
- Node-dispatch window phases are NOT in scope: a node dispatch's
  walk already runs window capture/bubble phases, and the M111/M112
  drain replay (`dispatch_event_for_drain` →
  `run_propagation_walk` in main) runs the MAIN window phases.
  M113 is strictly about `window.dispatchEvent` (target = window).

### §1.2 What the sandbox walk does today

- A sandbox `window.dispatchEvent(new Event('ping'))` runs the
  SANDBOX's window listeners synchronously (per-realm
  `window_listeners`), in registration order. Main listeners do
  not run — they are not in the sandbox's state — and nothing is
  queued, so the drain has nothing to replay. There is no engine
  test or gate covering this; it was never observed, only named
  as a follow-up (M111 §6 / M112 §6).

## §2. Design

### §2.1 A window variant of the pending entry

- Extend `PendingInlineDispatch` with a target enum, e.g.
  `DispatchTarget { Node(NodeRef), Window }` (preferred over a
  `target_is_window: bool` + `Option<NodeRef>` — type-safe, one
  construction site). Only one constructor exists today
  (`queue_inline_dispatch`, events.rs:42) — the change is local.
- Generalize the helper (or add `queue_window_dispatch`) with the
  same guard (`!is_document_realm`) and the same one-entry-per-
  dispatch rule. Call it from `dispatch_event_at_window` (before
  the walk), exactly like M112 did for `dispatch_js_event`.

### §2.2 Drain replay branches on the target

- `drain_pending_inline_dispatches` (lib.rs:1770): Node entries
  → `main.dispatch_event_for_drain` (unchanged); Window entries
  → a new `BoaRuntime::dispatch_event_at_window_for_drain`
  (runtime.rs, next to `dispatch_event_for_drain`): construct a
  fresh `EventState` + `wrap_event` in the MAIN runtime and call
  `dispatch_event_at_window`. NO body-onload bridge — that belongs
  to `dispatch_load` only; a replayed `window.dispatchEvent`
  must not run it.
- The replay runs on the MAIN runtime (`is_document_realm` true),
  so it can never re-queue itself — same guarantee as M112, by
  construction. Exactly-once is pinned by a test (§4.3).

### §2.3 Engine-driven window dispatches need no change (verify)

- `dispatch_popstate` / `dispatch_hashchange` / `dispatch_load` /
  the DCL window phase run on the MAIN runtime. The builder MUST
  verify (not assume) that none of them runs on a sandbox runtime
  — if one did, it would now queue, which would be wrong. Record
  the finding in the eval §2.

### §2.4 Out of scope (named, not authorized)

- IDL-set node `on*` with no content attribute (no drain trigger
  — next item in the chain, NOT this milestone).
- `stopPropagation` / `preventDefault` feedback into the sandbox
  walk's return value (needs synchronous delivery — later chain
  item, unchanged limitation).
- Synchronous cross-realm delivery (the `Rc<RefCell<BoaRuntime>>`
  TabJs refactor — later chain item).
- Timer-clock staleness (later chain item).
- `window.onload` / `body.onload` unification (later chain item).

## §3. Semantics (what the gates prove)

- After M113, a `window.dispatchEvent(...)` from a sandbox realm
  queues exactly one drain entry, and the main runtime replays
  the full window walk (its `addEventListener` AND `on*` window
  handlers, against the main global) at the start of the next
  BiDi command.
- Main-realm `window.dispatchEvent` is byte-identical:
  synchronous, listeners + `on*` fire in the dispatching evaluate.
- A sandbox window dispatch still does NOT run main window
  listeners synchronously inside the dispatching evaluate
  (sync-silence holds), and still does NOT run the sandbox's
  listeners in main (the replay runs main's table only).
- Exactly-once: one dispatch → one replay, even across two
  subsequent main evaluates; two dispatches → two replays.
- The sandbox's OWN window listeners still fire synchronously
  in the sandbox walk (isolation: a sandbox dispatch is visible
  to the sandbox itself, immediately).

## §4. Gates

### §4.1 Gate 1 — BiDi (new script, milestone convention)

New `crates/veyra-bidi/tests/client/puppeteer-window-dispatch-bidi.mjs`
(raw-WS BiDi client for the sandbox, Puppeteer for the main realm;
fixture: local HTTP server, one page, title "Window Fixture").
Assertions (6):
1. (sync) Inside the sandbox evaluate, after
   `window.dispatchEvent(new Event('ping'))`, the main listener
   has NOT fired yet (measured via a shared-DOM title the main
   listener sets — the sandbox cannot see main globals).
2. (deferred) After the next main command, the main
   `addEventListener('ping')` HAS fired, exactly once.
3. (deferred-on) The main `window.onping` IDL handler HAS fired
   deferred as well (same drain replay).
4. (sandbox-self) The SANDBOX's own `window.addEventListener`
   fires synchronously inside the sandbox evaluate (isolation:
   the sandbox sees its own dispatch immediately).
5. (control) A main-realm `window.dispatchEvent` fires the main
   listener synchronously (proves the listener works and main
   dispatch is unchanged).
6. (iso) The sandbox sees no main globals.
Log: `~/workspace/m112-logs/` is M112 — use
`~/workspace/m113-logs/gate1-bidi.log`.

### §4.2 Gate 1 — CDP (no new gate; existing coverage)

Main-realm window dispatch is already covered by the existing
regressions (`playwright-window-events` / `puppeteer-test-window-events`
— both must stay green in the regressions run, §5). No new CDP script.

### §4.3 Engine unit tests (extend `crates/veyra-engine-api/tests/sandbox_realms.rs`)

1. `window.dispatchEvent` from sandbox runs the main window
   listener deferred (mirror of M112 test 9: listener silent
   inside the sandbox evaluate — shared-DOM title read there —
   fired on the next main evaluate).
2. Exactly-once over two window dispatches (mirror of M112
   test 10: two dispatches → counter 2, second main read still 2).
3. The sandbox's own window listener fires synchronously in the
   sandbox walk (mirror of gate assertion 4 at engine level).
4. Main `window.on*` IDL handler fires deferred in the drain
   replay (mirror of gate assertion 3 at engine level).

### §4.4 Regressions

The new gate script is named `puppeteer-*.mjs`, so it joins the
existing regressions glob automatically. Expected regressions
count moves 128 → **129**.

## §5. Verification (parent, standard)

Own builds (debug + release) → Gate 1 BiDi (§4.1) → engine
unit tests (`sandbox_realms` + neighbors: `inline_scope_chain`,
`inline_handlers`, `readystate`, `exceptions`, `bidi_locate_nodes`,
BiDi lib 81/81) → battery (must move by EXACTLY the new-test
count; M11 hashes must not move) → regressions (129/129) → raw →
Gate 3 → probes (modern 11/11 both, old probe).

## §6. Follow-ups (named, not authorized — the rest of the chain)

- IDL-set node `on*` with no content attribute (no drain trigger).
- `stopPropagation` / `preventDefault` feedback (needs sync delivery).
- Synchronous cross-realm delivery (`Rc<RefCell<BoaRuntime>>`
  TabJs refactor).
- Timer-clock staleness (M111 §2.7).
- `run_scripts` main-vs-sandboxed order (unpinned, M111 §2.5).
- First-use-tax alternative (M107 §7.5).
- Session-scoped preload-script storage (M108 §5).
- Module namespace identity across realms (unprobed).
- `window.onload` / `body.onload` unification (M110 §6).
- Dedicated-worker realms (`unsupported operation`).
- Combined CDP+BiDi server (M111 §2.3).
