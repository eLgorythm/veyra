# M112 PLAN — Deferred cross-realm inline dispatch for ALL dispatch paths

## §0. Goal

M111's §2.9.1 deferred drain — an inline (`on*`) handler dispatched
from a sandbox realm runs in the main realm at the end of the BiDi
command — works ONLY for `Node.prototype.dispatchEvent()`. Testing
Veyra proved it (TEST_RESULTS.md §8 Finding 1, gate
`testcap-sandbox-deferred-handlers-bidi.mjs` 4/5, (7b) FAIL): an
inline `onclick` dispatched from a sandbox via `.click()` NEVER runs
— not synchronously, not deferred, not on later commands, timer ticks,
idle, navigation, or engine-level input. Root cause (parent audit,
2026-11-21): the drain entry is queued in exactly ONE place,
`dispatch_event_at_node`, and the fresh-event path `dispatch_js_event`
— used by `.click()`, focus/blur, change/input, reset, and engine
input — never queues. M112 hoists the queueing into a helper called
by BOTH dispatch paths, so the M111 deferred contract holds for every
way a page can dispatch an event.

## §1. Audit facts (parent-verified, 2026-11-21)

### §1.1 The two dispatch paths, and which one queues

- `dispatch_js_event(ctx, state, target, event_type, bubbles,
  cancelable)` (`crates/veyra-js/src/events.rs:42`): builds a fresh
  `EventState` + event object, calls `run_propagation_walk`
  directly. **Never queues a `PendingInlineDispatch`.** Callers:
  - `HTMLElement.click()` (`bindings.rs:1783` — `dispatch_js_event(
    ..., "click", true, true)`), the exact path the failing gate uses.
  - focus/focusin (`bindings.rs:815-816`), blur/change/focusout
    (`bindings.rs:832-836`).
  - form input/change/reset (`form.rs:663-664, 692-693, 698`).
  - Engine: `BoaRuntime::dispatch_event` / `dispatch_click`
    (`runtime.rs:3071` / ~3095) — including the engine input path
    (`page.click` → `input.performActions` → `dispatch_click`),
    which is why the testing drain-probe saw no drain on
    `page.click('#c')` either (nothing had ever been queued).
  - `dispatch_event_for_drain` (`runtime.rs:3114`) — the main-realm
    replay; safe (see §2.3).
- `dispatch_event_at_node(ctx, state, target, event_state, event_obj)`
  (`events.rs:68`): the ONLY queue site (lines ~88-112: pushes one
  `PendingInlineDispatch` when `!state.borrow().is_document_realm`,
  then calls `run_propagation_walk`). Callers:
  - `Node.prototype.dispatchEvent` (`bindings.rs:1768`) — the path
    M111's engine test 6 and the `page.select` regression use.
  - Form submit (`form.rs:571`).
  - Engine-driven DCL/load/hashchange/readystatechange
    (`runtime.rs:3183, 3313, 3415, 3467, 3514, 3552`) — main realm
    only, so the queue guard is a no-op there.
- The two functions are DISJOINT: `dispatch_event_at_node` calls
  `run_propagation_walk` directly, never `dispatch_js_event`. So
  adding queueing to `dispatch_js_event` cannot double-queue a
  `dispatchEvent()` dispatch.

### §1.2 The drain itself works — only the queue was empty

- Drain sites (engine, `lib.rs`): `after_js_for_in_realm` (line
  1812) and the three `_in_realm` entry points (2583, 2689, 2769)
  drain BEFORE the command's JS runs. Verified present and correct.
- Engine test 6 (`sandbox_dispatch_runs_inline_handler_in_main`,
  `sandbox_realms.rs:214`) passes: a `change` dispatched from `iso`
  via `dispatchEvent` runs the inline `onchange` in main, exactly
  once per dispatch over two dispatches, no script errors. The
  `puppeteer-inline-handlers-bidi` regression (the `page.select`
  flow) is green in the parent's 125/125 M111 run. The mechanism is
  sound; it was just never fed on the `.click()` path.
- Testing evidence (TEST_RESULTS.md §7/§8): gate 4/5 — (7a) handler
  NOT synchronous inside the sandbox evaluate ✓, (7b) deferred
  effect after the command ✗ (title stays "Defer Fixture" after
  5 s polling), (8a) main `addEventListener` silent on sandbox
  dispatch ✓, (8b) control fires on main dispatch ✓, (iso)
  sandbox sees no main globals ✓. Parent re-ran the gate unchanged
  (exit 1, identical output); three throwaway diagnostics (raw reads,
  idle, `awaitPromise`, second navigation, sandbox re-ticks,
  `localStorage` side effect) all still "Defer Fixture"; drain-probe
  (`~/workspace/testcap-verify-v/drain-probe.log`, throwaway, deleted
  after): engine-level `page.click('#c')` — #c has NO handler, so
  only a drain could change the title — title unchanged immediately
  and after 1 s; control main click on #b sets "handled" at once.
- The M111 eval §2.9.1 claim ("inline `on*` from a sandbox runs in
  main but DEFERRED") is therefore FALSE for every
  `dispatch_js_event` path. A correction note is now in the M111
  eval (§2.9.1) and at the queue site (`events.rs`, above the queue
  block). The M111 §7 verdict stands for the `dispatchEvent` path
  only.

### §1.3 What the drain replay does today

- `dispatch_event_for_drain` (`runtime.rs:3107`) calls
  `dispatch_js_event` on the MAIN runtime and skips the click
  default action (the sandbox walk's binding already ran it).
  The sandbox walk's `sync_inline_handler_for_dispatch` is a
  no-op and the `run_phase` snapshot skips getter-compiled inline
  entries, so a handler cannot run twice (M111 §2.9.1). None of
  that changes in M112.

## §2. Design

### §2.1 One queueing helper, called by BOTH paths

- Extract the queue block now in `dispatch_event_at_node` into a
  helper in `events.rs`, e.g. `queue_inline_dispatch(state, target,
  event_type, bubbles, cancelable)` — same guard
  (`!state.borrow().is_document_realm`), same one-entry-per-dispatch
  push into `SharedDocState::pending_inline_dispatches`, same
  comment (plus a line noting both callers).
- Call the helper from `dispatch_js_event` (before
  `run_propagation_walk`) and replace the inline block in
  `dispatch_event_at_node` with a call to the helper. One queueing
  implementation; no double-queue (the paths are disjoint, §1.1).
- NO change to: the `PendingInlineDispatch` shape, the drain sites,
  the drain replay, the deferred contract (handler runs at the
  start of the NEXT BiDi command, before its JS runs — still NOT
  synchronous inside the dispatching evaluate), or
  `sync_inline_handler_for_dispatch` / the `run_phase` snapshot
  skip.

### §2.2 `dispatch_event_for_drain` stays safe by construction

- The replay calls `dispatch_js_event` on the MAIN runtime, whose
  `is_document_realm` is true, so the new helper call inside
  `dispatch_js_event` is a no-op there — a drained event can never
  re-queue itself. Add an engine test pinning exactly-once delivery
  over two `.click()` dispatches (the mirror of test 6) so a future
  change that broke this would fail loudly, not silently re-queue.

### §2.3 Engine input path needs no change (verify, don't assume)

- Engine input (`page.click` → `dispatch_click` →
  `dispatch_event` → `dispatch_js_event`) runs on the MAIN runtime,
  so it dispatches main handlers synchronously today and must keep
  doing so. After the fix it also queues NOTHING (main realm). The
  builder MUST verify (not assume) that the input path calls
  `after_js_for`/`after_js_for_in_realm` — if it does, a queued
  sandbox dispatch would also drain after an engine input event;
  if it does not, the drain still happens at the next BiDi command,
  which is the documented contract. Either way the gate (§4.1)
  is the arbiter; record the finding in the eval §2.

### §2.4 Out of scope (named, not authorized)

- Window dispatches (`dispatch_event_at_window`): no queueing.
  Puppeteer registers no window listeners from isolated realms.
- `stopPropagation` / `preventDefault` feedback from main handlers
  into the sandbox walk's return value (M111 limitation, unchanged).
- Synchronous delivery (a hook that ran the main handler inside
  the sandbox evaluate would need the `Rc<RefCell<BoaRuntime>>`
  TabJs refactor — M111 §2.9).

## §3. Semantics (what the gates prove)

- After M112, EVERY node dispatch from a sandbox realm — whether
  via `dispatchEvent(...)`, `.click()`, `.focus()`/`.blur()`,
  form input/change/reset, or any other `dispatch_js_event` caller
  — queues exactly one drain entry, and the main runtime replays
  it (full walk, inline `on*` against the main global) at the
  start of the next BiDi command.
- Main-realm dispatch is byte-identical: synchronous, inline
  handlers and `addEventListener` fire in the dispatching evaluate.
- A sandbox dispatch still does NOT run main `addEventListener`
  listeners in the sandbox walk itself (8a holds), and still does
  NOT run the inline handler synchronously inside the dispatching
  evaluate (7a holds). Only the deferred replay changes: it now
  actually happens.
- Exactly-once: one dispatch → one replay, even across two
  subsequent main evaluates; two dispatches → two replays.

## §4. Gates

### §4.1 Gate 1 — BiDi (adopt the testing gate as-is)

Run `crates/veyra-bidi/tests/client/testcap-sandbox-deferred-handlers-bidi.mjs`
UNCHANGED: **5/5, exit 0**. This is the gate that caught the bug; do
NOT edit it to make it pass — if an assertion needs changing, that is
a finding to record, not a fix-up. Log:
`~/workspace/m112-logs/gate1-bidi.log`.

### §4.2 Gate 1 — CDP (no new gate; existing coverage)

Main-realm `.click()` synchronicity is already covered by the
existing regressions (`playwright-inline-handlers.mjs`,
`puppeteer-inline-handlers-bidi.mjs` — both must stay green in the
regressions run, §5). No new CDP script.

### §4.3 Engine unit tests (extend `crates/veyra-engine-api/tests/sandbox_realms.rs`)

1. `.click()` from sandbox runs the inline `onclick` in main,
   deferred (mirror of test 6 with `click()`: sandbox
   `document.getElementById('b').click()`; main evaluate reads
   the title `handled` on the NEXT evaluate, not inside the
   sandbox evaluate).
2. Exactly-once over two `.click()` dispatches (mirror of test 6's
   second half: two clicks → the log/title shows the handler ran
   twice, not three or four times — i.e. the drain replay does not
   re-queue).
3. Main `addEventListener('click')` stays silent on a sandbox
   `.click()` (engine-level shape of gate 8a: register a main
   listener setting a flag, sandbox `.click()`, main reads flag
   `false` after the drain).
4. `dispatchEvent` path still works (existing test 6, untouched —
   must stay green; it pins the helper refactor didn't break the
   old path).

### §4.4 Regressions glob

Extend the regressions runner glob with `testcap-*.mjs` (the three
testing scripts in `crates/veyra-bidi/tests/client/`, all green per
TEST_RESULTS.md: deferred-handlers 4/5 → 5/5 after M112, observer
4/4, select 9/9). Expected regressions count moves 125 → **128**.

## §5. Verification (parent, standard)

Own builds (debug + release) → Gate 1 BiDi (§4.1, as-is) → engine
unit tests (`sandbox_realms` + neighbors: `inline_scope_chain`,
`inline_handlers`, `readystate`, `exceptions`, `bidi_locate_nodes`,
BiDi lib 81/81) → battery (must move by EXACTLY the new-test count;
M11 hashes must not move) → regressions (128/128 incl. the three
testcap scripts; the M111 BiDi + CDP gates and the M107 second-nav +
M105 await gates stay green) → raw → Gate 3 → probes (modern 11/11
both, old probe).

## §6. Follow-ups (named, not authorized)

- Window dispatch from a sandbox realm (`dispatch_event_at_window`
  has no queueing — §2.4).
- `stopPropagation` / `preventDefault` feedback into the sandbox
  walk (M111 limitation, unchanged).
- Synchronous cross-realm delivery (needs the
  `Rc<RefCell<BoaRuntime>>` TabJs refactor — M111 §2.9).
- Timer-clock staleness (M111 §2.7 — the gate's 50 ms timer can
  still resolve early; unrelated to the drain).
- Whether engine input drains queued dispatches (§2.3 finding —
  record it in the eval §2 either way).
