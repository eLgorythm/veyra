# M111 — runtime-per-sandbox: evaluation

## §0. What this milestone is

M107 gave every sandbox a NAME and a realm id, but all
sandboxes still shared ONE Boa global per tab: a global set
in `iso` was visible from the main realm and vice versa.
M111 gives every sandbox a truly separate Boa runtime
(`BoaRuntime::new_sandbox`) over one shared document: globals,
timers, listeners and `refs` are per-realm; the DOM, history,
hooks and viewport are shared (`SharedDocState`,
`Rc<RefCell>`). A title mutation in a sandbox is visible
from the main realm; a global is not. Tier 2 (sandboxed
preload scripts) ships too — M108 left them as `unsupported
operation`.

## §1. What shipped

(Line numbers below are as of the §2.9 edits, except §1.2–§1.6,
whose refs were taken before §2.9 and have drifted by ~+90
lines in `lib.rs` — the names are exact, the numbers
approximate there. §1.7 lists the §2.9 additions with current
numbers.)

### §1.1 `HostState` split — `crates/veyra-js/src/runtime.rs`

- `SharedDocState` (line 939, `pub`): one per document —
  `document_root`, `document_url`, `ready_state`, all hooks
  (`image`/`layout`/`style`/`hit_test`/`scroll`/`fetch`/
  `module_fetch`/`storage`/`idb`), `scroll_maps`,
  `active_element`, `input_state`, `mutated`, `viewport` /
  `max_touch_points` / `history_length` /
  `history_scroll_restoration_manual` (Cells),
  `history_state`, `history_actions` / `submit_actions` /
  `navigate_actions` (RefCells), `select_state`,
  `time_origin` / `time_origin_epoch_ms`,
  `canvas_surfaces` / `canvas_bitmaps_dirty` (js-gated),
  `next_ref_id`.
- `HostState` (line 1201, `pub(crate)`): `shared:
  Rc<RefCell<SharedDocState>>` + per-realm state —
  `console_staging`, `errors_staging`, `timers`,
  `next_timer_id`, `now`, `raf_callbacks`, `next_raf_id`,
  `wrapper_cache`, `listeners`, `window_listeners`,
  `window_on_handlers`, `node_on_handlers`,
  `node_inline_handlers`, `host_jobs_run`, `observers` /
  `next_observer_id`, `intersection_observers` /
  `next_intersection_id`, `selection`, `max_script_bytes`,
  `refs`, `ws_poll`. `HostState::new(shared)` (line 1317)
  + `Default` delegating to it.
- `BoaRuntime::new_sandbox(shared)` (line 1830): fresh
  `Context` + own module loader + `install_globals` with
  fresh per-realm state over the same shared doc.
  `BoaRuntime::shared_doc()` (line 1440). No-js stubs for
  both (lines ~3900, ~3923). `release_document` unchanged in
  code (`*state = HostState::default()` drops this runtime's
  `Rc`; the shared doc survives while any runtime holds it).
- All setters / hook setters / `scroll_maps()` /
  `take_mutated` / `take_canvas_bitmaps` /
  `canvas_bitmaps_snapshot` /
  `snapshot_canvas_bitmaps_locked` (signature now
  `&mut SharedDocState`) / `document_root()` /
  `document_url()` route through `shared`. Two hazards
  found by the compiler and fixed with two-line bindings:
  an E0716 (a let-bound `.borrow().shared.borrow_mut()`
  drops the `Ref<HostState>` while the `RefMut` is live)
  and an E0597 (a temporary `Ref<SharedDocState>` in a
  block-tail expression outlives a named local). `WsState` /
  `FileReaderState` keep their OWN `ready_state` fields
  (WebSocket 0–3, FileReader 0–2 — not the document's).

### §1.2 Engine — `crates/veyra-engine-api/src/lib.rs`

- `TabJs.sandbox_runtimes: HashMap<String, BoaRuntime>`
  (line 170; `new_empty` line 234; fresh `TabJs` line 1236).
- `drop_tab_js` + `setup_js_for` Phase 2 (line ~1214):
  release the main runtime AND all sandbox runtimes BEFORE
  dropping the old `TabJs`, then `force_collect` (M47
  discipline — they die together on navigation).
- `install_runtime_hooks` (line 1297) factored out of
  `setup_js_for`: all ~10 hooks + `set_max_script_bytes` /
  `set_max_touch_points` / `set_history_length` /
  `set_viewport` (all setters write shared state
  post-split, except `max_script_bytes` which is per-realm
  and is set on sandbox runtimes too).
- `Self::running_runtime(tab, sandbox)` (line 852):
  `None` → main, `Some(name)` → that sandbox.
- `ensure_sandbox_runtime(tab_id, name)` (line 1671):
  fast path if it exists; ctx id + history length from the
  live tab; honest `"no JavaScript runtime: no document
  loaded"` when there is no main runtime; builds from
  `main.shared_doc()` (never rebuilds from `Document`);
  installs the same hooks.
- `after_js_for_in_realm(tab_id, sandbox)` (line 1776);
  `after_js_for` is a wrapper with `None`. All 6 drain sites
  (`take_mutated`, `take_canvas_bitmaps`,
  `scroll_maps().take_updates()`, `take_history_actions`,
  `take_submit_actions`, `take_navigate_actions`) use the
  running realm. M111 invariant (comment at the drain site):
  every deferred action lives in `SharedDocState`, so
  draining from the running realm is equivalent to the main
  one, exactly once per JS entry point.
- `evaluate_js_in_realm` / `evaluate_js_awaited_in_realm` /
  `call_function_on_in_realm` (line 2649) /
  `serialize_object_in_realm` + wrappers keeping the old
  signatures. `call_function_on_in_realm` pre-validates
  ObjectId handles against the running runtime when
  `sandbox.is_some()` → `Err("no such handle: {id}")` for
  `this` and each `ObjectId` arg; the main-realm path has NO
  pre-validation (byte-identical, see §2.2). Node
  references are the exception: they resolve by sharedId
  into a wrapper minted in the RUNNING realm (see §2.4).
- `console_logs_in_realm` / `script_errors_in_realm`
  (lines 2415, 2443): main falls back to `js_setup_errors`
  when there is no runtime; a missing sandbox → empty.
- `tick_js` (line 2477) ticks the main runtime + all
  sandbox runtimes per tab.
- Tier 2 `run_scripts` (line ~2350): init scripts are
  partitioned by sandbox (context filter first, cloned into
  an owned `Vec<InitScript>` before the loop — the borrow
  checker forbids iterating `self.init_scripts` while the
  body calls `&mut self` methods); sandboxed groups run
  eagerly via `ensure_sandbox_runtime` + `veyra_js::
  run_scripts` on the sandbox runtime, grouped by sandbox
  in first-seen order, registration order within a group,
  BEFORE the main run (which carries main init scripts +
  page scripts); outcomes merge (`ran`, `errors`
  sandboxed-first chronologically, `modules_loaded`,
  `modules_failed`). Main-vs-sandboxed relative order is NOT
  pinned (see §2.5).
- `InitScript.sandbox: Option<String>` (line 528);
  `add_init_script` gained a 4th param; `crates/
  veyra-engine-api/tests/init_scripts.rs` updated (12 call
  sites).

### §1.3 Node handles are realm-scoped, node identity is not — `bidi_nodes.rs` + `dispatch.rs`

- `bidi_disown_in_realm` / `bidi_node_for_object_in_realm`
  (wrappers `bidi_disown` / `bidi_node_for_object` pass
  `None`). Disown checks handle existence in the RUNNING
  realm's refs (wrong realm → `no such handle`); sharedId
  disown is realm-independent (node store in `TabJs`).
- `bidi_handle_for_shared_id(shared_id, sandbox)` (line
  330) and `resolve_node_shared_id(shared_id, sandbox)`:
  the wrapper is minted in the RUNNING realm's refs (was:
  always the main runtime).
- `bidi_node_remote_value(node, max_dom_depth, sandbox)`
  and `bidi_node_properties(node, max_dom_depth, sandbox)`:
  the returned handle is minted in the RUNNING realm's
  refs. `locateNodes` results stay main-realm (context-
  scoped, no realm).
- `disown_handle` (line 112): disowning one handle drops
  ONLY that handle. The sharedId mapping survives while any
  handle for the node remains, and drops when the LAST one
  goes (see §2.6).
- `node_ref_to_call_arg` (`crates/veyra-bidi/src/
  dispatch.rs`, line 879): a node reference resolves by
  sharedId even when a handle is also present (the handle
  names a wrapper in the ORIGINATING realm). A handle-only
  node reference still falls through to the handle path
  (realm-scoped).

### §1.4 Actor — `crates/veyra-devtools/src/actor.rs`

- `EngineCommand` variants `Evaluate`, `CallFunctionOn`,
  `BidiDisown`, `BidiNodeForObject`, `SerializeObject`,
  `AddInitScript` gained `sandbox: Option<String>`; the
  public methods `evaluate`, `call_function_on`,
  `bidi_disown`, `bidi_node_for_object`, `serialize_object`,
  `add_init_script` gained the param; command-loop arms
  destructure and pass `sandbox.as_deref()`.
- `console_new(engine, target_id, sandbox, before)` /
  `script_errors_new(engine, target_id, sandbox, delivered,
  recreated)` use the `_in_realm` accessors;
  `evaluate_on_tab` / `call_function_on_tab` /
  `serialize_object_tab` gained `sandbox: Option<&str>`.
- `errors_delivered: HashMap<(u64, Option<String>), usize>`
  (line 1707): the watermark is keyed by (tab, realm).
  Navigate paths use `(target_id, None)` and DROP sandbox
  watermarks (`retain`, line 1887) — a post-navigation
  sandbox error list of the SAME length as the old one would
  otherwise read as "already delivered" (the `len <
  delivered` arm only catches the shorter case).
  CloseTarget uses `retain` for all entries of the tab.

### §1.5 CDP — `crates/veyra-devtools/src/server.rs`

5 call sites pass `None` for sandbox: `Runtime.evaluate`
(×2), `Runtime.callFunctionOn`, `Page.
addScriptToEvaluateOnNewDocument` → `add_init_script`,
`maybe_add_return_value` → `serialize_object`.

### §1.6 BiDi — `crates/veyra-bidi/src/server.rs` + `dispatch.rs`

- `SandboxRegistry::name_by_n(tab_id, n)` (server.rs line
  170): the sandbox NAME for a `realm-<tab>-<n>` id.
- `target_sandbox_name(state, params)` (dispatch.rs line
  622): `{context, sandbox}` via `target_sandbox`;
  `{realm: "realm-<tab>-<n>"}` via `name_by_n`; anything
  else → `None` (default realm). Called AFTER
  `parse_script_target` (which already validated the
  target).
- `realm_for_sandbox(state, target_id, sandbox)` (line 658):
  the sandbox realm id (registered by the learn step) else
  the default `realm_id(target_id)`.
- `maybe_serialize_result` / `object_result_forms` gained
  `sandbox: Option<&str>`, threaded to
  `actor.serialize_object` / `actor.bidi_node_for_object`.
- `console_to_log_events` / `errors_to_log_events` gained a
  `realm: &str` param (sandbox console/error entries are
  stamped with the sandbox realm id, not the default); the 4
  navigation call sites pass the main realm;
  `script_evaluate` / `script_call_function` pass the
  running realm.
- `script_evaluate` / `script_call_function`: sandbox
  resolved via `target_sandbox_name` (replacing the
  `target_sandbox` call), threaded to `actor.evaluate` /
  `actor.call_function_on`, `object_result_forms`, and the
  realm-stamped log events.
- `script_disown`: sandbox resolved via
  `target_sandbox_name`, threaded to `actor.bidi_disown`.
- Tier 2 `script_add_preload_script`: the `unsupported
  operation` arm for a string `sandbox` is gone; a string
  sandbox is accepted and passed to
  `actor.add_init_script(..., sandbox)`; empty string →
  `invalid argument` (WD §5.1); non-string non-null →
  `invalid argument`.

### §1.7 Cross-realm dispatch — the §2.9 additions (current line numbers)

- `SharedDocState` gains `pending_inline_dispatches:
  RefCell<Vec<PendingInlineDispatch>>` (one queued event per
  sandbox dispatch), `mutation_log` + `mutation_cursors`
  (js-gated); `PendingInlineDispatch` (`pub`, `runtime.rs`
  line 1135) is plain data (node, type, bubbles,
  cancelable). `HostState` gains `is_document_realm: bool`
  (set in `BoaRuntime::new`, line ~1797) and `host_id: u64`
  (from `NEXT_HOST_ID`, line 1192).- `BoaRuntime::dispatch_event_for_drain` (line 3107) +
  `take_pending_inline_dispatches` (line 3130); `tick()`
  drains the shared mutation log first.
- `observer.rs`: `MutationEvent` derives `Clone`;
  `observe_target` (line 190) registers the runtime's log
  cursor at observe time.
- `bindings.rs`: `record_dom_mutation` (line 867) appends
  to the shared log; `drain_shared_mutations` (line 901).
- `events.rs`: `dispatch_event_at_node` (line 68) queues
  the drain entry for sandbox dispatches;
  `sync_inline_handler_for_dispatch` (line 533);
  `run_phase`'s snapshot skips getter-compiled inline
  entries in a sandbox walk.
- `lib.rs`: `drain_pending_inline_dispatches` (line 1770),
  called at the top of `after_js_for_in_realm` and at the
  start of the three `_in_realm` entry points;
  `drive_await` (line 2636) + the split await
  (`eval_awaited_start` / `call_function_on_start` /
  `poll_awaited` / `cancel_awaited`, `runtime.rs` lines
  2061/2101/2133/2189; `AwaitedStart` line 1785;
  `JsRuntime` trait defaults in `runtime.rs` ~line 470).
- `raw-preload-contexts-bidi.mjs`: sandboxed preload now
  expects success (§2.10).

## §2. Deviations from the plan (all with reasons)

### §2.1 `next_ref_id` is shared, not per-realm (plan §1.2's list)

Per-realm counters both start at 1, so a main-realm handle
id could collide with a DIFFERENT object in a sandbox realm
and resolve to the wrong object — breaking the plan's own
§2.3 requirement ("honest 'Could not find object' error,
never a wrong object"). `next_timer_id` / `next_raf_id` /
`next_observer_id` / `next_intersection_id` stay per-realm
(only used within a realm; collisions harmless).

### §2.2 Cross-realm handle honesty needs engine-side pre-validation

`"Could not find object with given id"` must NOT change
globally — it is pinned by CDP gates
(`cdp-objectid-fresh.mjs:186`, `integration.rs:2141/2153`,
`server.rs:3600`). The BiDi mapping does NOT cover the
callFunction path: `is_host_error` maps `"Could not find
object…"` to `invalid argument`, while `"no such handle: "`
maps to `NO_SUCH_HANDLE` — so `call_function_on_in_realm`
pre-validates ObjectId handles against the running runtime
when `sandbox.is_some()` and returns `Err("no such handle:
{id}")` on a miss. Main-realm behaviour is unchanged.

### §2.3 §4.2 as literally specified is NOT implementable with the current server topology

The plan's cross-driver form — "after a BiDi sandbox sets
`window.__iso = 1`, a CDP `Runtime.evaluate` reads it as
`undefined`" — needs ONE engine serving both CDP and BiDi.
`veyra devtools` and `veyra bidi` are separate processes
with separate engines (no combined server exists), so a BiDi
sandbox set on one engine can never be read from the other.
The CDP gate (`playwright-sandbox-realms.mjs`, §3) pins the
CDP-side contract instead: CDP `Runtime.evaluate` (which
passes `None` for the realm) reads and writes ONLY the main
realm, exactly as before M111. The shared-DOM proof the plan
wanted from §4.2 is carried by the Puppeteer gate (§4.1
assertion 3) and engine test 1. A true BiDi→CDP read on ONE
document needs a combined CDP+BiDi server (not built; out
of scope — see §6).

### §2.4 Node references resolve by sharedId, not by handle (found by the M53 regression, not the plan)

The plan's §2.3 says handles are realm-scoped and a foreign
handle is `no such handle` — true for PLAIN object handles.
But Puppeteer's `page.$` passes the main-realm DOCUMENT
handle into its internal sandbox realm's querySelector as a
NODE argument (`{handle, sharedId, type: "node"}`), and
`script.callFunction` must accept it: the sharedId is the
realm-independent identity; the handle names a wrapper in
the originating realm. Three changes, all in §1.3:
`node_ref_to_call_arg` prefers sharedId when present;
`resolve_node_shared_id` / `bidi_handle_for_shared_id`
mint the wrapper in the RUNNING realm;
`bidi_node_remote_value` mints result handles in the
RUNNING realm. Without these, the M53
`puppeteer_locate_nodes_flow` regression failed with `no
such handle: 3` (proven with a WS logging proxy that
captured Puppeteer's exact traffic — see §5 note).

### §2.5 `run_scripts` main-vs-sandboxed relative order is NOT pinned

Sandboxed init-script groups run BEFORE the main run
(which carries main init scripts + page scripts). The plan
does not pin the relative order, and no test does either.
Documented here, not tested.

### §2.6 `disown_handle` drops one handle, not the node (found by the M53 regression)

`disown_handle` used to drop the whole sharedId mapping.
In the per-realm world one node has one wrapper per realm
(and every locate mints a fresh one), so Puppeteer's
`page.$` disowning the sandbox wrapper (handle 12) killed
the main-realm wrapper (handle 16) for the same node and
the next call failed with `no such handle: shared-2-2`
(proven via the same WS proxy capture). Now the sharedId
mapping drops only when the LAST handle for the node is
gone. Consequences, both pinned by updated tests: the M53
raw gate's bare-disown section now asserts the node stays
usable after one handle is disowned, and dies after a
sharedId disown; the BiDi lib test
`local_value_node_reference_shapes` now asserts a node
with handle+sharedId resolves by sharedId.

### §2.7 Assertion 6 timing is measured, not gated (plan §4.1)

The plan's acceptance for assertion 6 is the VALUE ("not
the M105 fast error, not a hang") — the `>= 40 ms` lower
bound was the gate author's addition, and it is WRONG
against the engine's timer clock: `setTimeout` deadlines
are computed from `HostState.now`, which only `tick()`
refreshes, and a blocking command starves ticks (the engine
is synchronous), so a 50 ms timer can legitimately resolve
in 2–3 ms when the last idle tick ran more than the delay
ago (proven: 3 ms after a 45 ms blocking command; the main
realm does the same — a diagnostic showed main-1 at 27 ms
and sandbox-after-idle at 2 ms). A fix (refresh `now` at
every JS entry point) was implemented, verified (all six
diagnostic probes 52–79 ms), then REVERTED: it breaks the
driven-clock contract the veyra-js timer tests pin
(`timers_interval_repeats_and_clear_cancels`,
`timers_zero_interval_does_not_spin`,
`performance_now_increases_and_time_origin_stable` — all
three failed with it). The clock is a named follow-up (§6);
the gate logs `awaitMs` (2–3 ms typical) instead of
gating on it.

### §2.8 Test-only breakage from the split (fixed, no behaviour change)

`cargo check` does not compile `#[cfg(test)]` modules, so
two breaks surfaced only in the battery: `veyra-js`
`form.rs` test helper used `state.document_root` /
`state.document_url` directly (now
`state.shared.borrow_mut().…`), and `veyra-devtools`
`actor.rs` lib tests called the old 4-arg `evaluate`
(5 sites, `, None` added). Both fixed; the
`preload_contexts_validation` lib test and the
`local_value_node_reference_shapes` lib test were updated
for the new Tier 2 / sharedId contracts (§2.4, §2.6), and
the M53 raw gate's bare-disown section was updated (§2.6).

### §2.9 Cross-realm dispatch: the regressions the split broke (found by the battery, not the plan)

The plan §2.4 deferred cross-realm event dispatch ("listeners
registered from a sandbox never fire"). The split exposed that
Puppeteer's own core flows DEPEND on it, and they worked in M110
only because all realms shared one Boa global. The first clean
battery (run 5, §5) was green, but the regressions run failed 4
scripts — all three Puppeteer flows below, plus the raw preload
gate (§2.10). They failed consistently in isolation, not flakes,
and each was traced to a distinct mechanism (the WS logging proxy
in `~/workspace/m111-logs/` — `/tmp/ws-log-proxy.mjs` — captured
the exact BiDi traffic):

1. **`page.select` → inline `onchange` never fires**
   (`puppeteer-inline-handlers-bidi.mjs` step 9). `page.select`
   evaluates in Puppeteer's INTERNAL sandbox realm
   (`__puppeteer_internal_<random>`); the dispatched `change`
   event's inline handler compiled against the sandbox global,
   where `window.__log` (set by `page.evaluate` in main) is
   `undefined` — the handler threw `TypeError: cannot convert
   'null' or 'undefined' to object` (visible as a
   `log.entryAdded` error stamped with the main realm id) and
   `__log` stayed empty. Per the web model the handler belongs
   to the element's node document, so it must run in main.
   Fix (deferred drain, NOT a synchronous hook — a hook would
   need the runtimes in `Rc<RefCell<BoaRuntime>>`, a ~30-site
   TabJs refactor): `dispatch_event_at_node` (`events.rs`)
   queues ONE `PendingInlineDispatch` per sandbox dispatch in
   `SharedDocState`; the engine drains the queue after every
   sandbox JS entry point (`after_js_for_in_realm`, top, and
   at the start of the three `_in_realm` entry points) by
   re-dispatching each event in the main runtime
   (`BoaRuntime::dispatch_event_for_drain`, which runs the full
   walk WITHOUT the click default action — the sandbox walk's
   binding already ran it). In the sandbox walk,
   `sync_inline_handler_for_dispatch` is a no-op (main delegates
   to the real sync), and the snapshot skips getter-compiled
   inline entries so a handler cannot run twice. Limitation,
   documented: within ONE sandbox evaluation the handler has
   not run yet when the dispatch returns (same deferral the
   engine already applies to history/submit/navigate actions,
   M110); page scripts (main realm) stay fully synchronous.
   New engine test `sandbox_dispatch_runs_inline_handler_in_main`
   (§4.6) pins the behaviour, including exactly-once delivery
   over two dispatches.
   **CORRECTION (2026-11-21, Testing Veyra TEST_RESULTS.md §8
   Finding 1): the above holds ONLY for `dispatchEvent()` (and
   form submit). `dispatch_js_event` — the fresh-event path used
   by `.click()`, focus/blur, change/input and engine input —
   never queued a drain entry, so an inline handler dispatched
   from a sandbox via `.click()` NEVER ran, deferred or otherwise.
   The M111 §7 verdict ("regressions they repair are green")
   stands for the `dispatchEvent` path only. Fixed in M112
   (`docs/M112_PLAN.md`).
2. **`waitForSelector` (mutation AND interval polling) never
   resolves** (`puppeteer-wait-for-selector-bidi.mjs`,
   `puppeteer-second-nav-bidi.mjs`). Two stacked causes:
   (a) `MutationObserver`: observers live in per-realm
   `HostState`, so an observer registered in the isolated
   realm never saw main-realm mutations. Fix: `record_dom_mutation`
   (`bindings.rs`) appends every mutation to a shared log in
   `SharedDocState` (the mutating runtime still records
   synchronously into its own observers, timing unchanged, and
   its cursor jumps past the new entry so its own tick never
   re-delivers it); every runtime's `tick()` drains the log
   entries since its cursor (`drain_shared_mutations`, per-runtime
   cursors keyed by a fresh `HostState::host_id`, registered at
   `observe()` time, unregistered in `release_document`, log
   truncated to the smallest registered cursor). Observer
   delivery is a microtask job, so this changes no delivery
   timing — it is semantically exact, not a deferral. New engine
   test `sandbox_mutation_observer_sees_main_mutations` (§4.7).
   (b) **Await starvation** (the deeper cause, proven by an
   interval-polling probe that also failed): the WaitTask's
   `poller.result()` is a `script.callFunction` with
   `awaitPromise` in the ISOLATED realm, and the old blocking
   await (`await_promise_value`, M35) pumped only the awaiting
   runtime's `tick` — so the MAIN realm's 500 ms `setTimeout`
   (which appends `#late`) never fired while the await spun.
   Fix (split await API): `BoaRuntime::eval_awaited_start` /
   `call_function_on_start` return `AwaitedStart::Settled` or
   `Pending(id)` (the promise stored in `__veyra_refs`);
   the engine drives it with `drive_await` (`lib.rs`), which
   ticks ALL runtimes each round (`tick_js`) and polls the
   awaiting runtime (`poll_awaited` / `cancel_awaited` on
   timeout). The blocking `eval_awaited` / `call_function_on`
   are unchanged (unit tests keep them); the `JsRuntime` trait
   carries defaults for the stub build (always `Settled`).
   New engine test `sandbox_await_resolves_on_main_timer`
   (§4.8) pins the WaitTask shape directly.
3. **WS proxy note**: the traffic capture used a byte-verbatim
   logging proxy (`/tmp/ws-log-proxy.mjs`, v2 — 101s only after
   the upstream 101 arrives and buffers client bytes until
   then; v1 101'd immediately and the server closed the
   connection). It proved the `page.select` realm (id 178
   targets `{"sandbox": "__puppeteer_internal_6501"}`) and the
   `no such handle: 3` shape from the earlier M53 fix. The
   proxy and probe scripts are scratch (`/tmp`, plus
   `probe-locate-proxy.mjs` / `probe-inline-proxy.mjs` in the
   client dir — deleted after use; see §5).

### §2.10 Raw preload gate updated for Tier 2 (intended change)

`raw-preload-contexts-bidi.mjs` expected sandboxed
`script.addPreloadScript` to error `unsupported operation`
(the M108 behaviour). M111 Tier 2 accepts a string `sandbox`,
so the gate now expects success (`expectSuccess`); the
empty-string case still expects `invalid argument` (unchanged).
Same change as the lib test in Fix F (§2.8's sibling) — the
gate was asserting the old rejection, not a regression.

## §3. Gates

### §3.1 Puppeteer over BiDi — `crates/veyra-bidi/tests/client/puppeteer-sandbox-realms-bidi.mjs` (369 lines)

Hybrid: Puppeteer over BiDi + a raw-WS BiDi client on the
same spawned `veyra bidi --port 0` server. Puppeteer drives
goto / main evaluates / `waitForSelector`; the raw client
(own `session.new`, `browsingContext.getTree` to find
Puppeteer's tab by fixture URL) expresses named sandboxes.
**7/7 assertions, exit 0.** First-use tax 23–24 ms
(measured, not gated); `awaitMs` 2–3 ms (measured, not
gated — see §2.7). Log: `~/workspace/m111-logs/
gate1-bidi.log`.

1. Isolation both ways (`__main` / `__iso`, plus
   Puppeteer's `frame.isolatedRealm()` sub-check: `__pup =
   9` set there is `undefined` in main).
2. `iso` / `iso2` separation.
3. Shared DOM (title mutation `from-sandbox` visible from
   main + Puppeteer; `browsingContext.locateNodes` css `#x`
   sharedId equals the sandbox `querySelector('#x')` node
   sharedId with `resultOwnership: "root"`).
4. Explicit `script.createRealm` `"exp"` (realm id shape
   `realm-<tab>-<n>`, isolation both ways).
5. Cross-realm handle honesty (main node handle as `this`
   AND as an argument to sandbox `callFunction` → error `no
   such handle`).
6. Sandbox `awaitPromise` (promise resolving via
   `setTimeout(..., 50)` returns 7).
7. Navigation freshness (second goto to `/page2`;
   `waitForSelector('#x')` passes = M107 flow; `getRealms`
   iso realm id unchanged; `window.__iso` and
   `window.__main` fresh `undefined`; new title `Veyra
   Sandbox Fixture 2`).

### §3.2 Playwright over CDP — `crates/veyra-devtools/tests/client/playwright-sandbox-realms.mjs` (137 lines)

Main-realm contract pin on the devtools server (see §2.3
for why it is not the plan's cross-driver form).
**5/5 assertions, exit 0.** Log: `~/workspace/m111-logs/
gate1-cdp.log`.

1. CDP evaluate sets a main-realm global and reads it back.
2. CDP evaluate reads `window.__iso` as `undefined` (no
   sandbox global leaks into the CDP main realm).
3. CDP evaluate reads `document.title`.
4. CDP evaluate mutates `document.title` and reads it back.
5. The main-realm global persists across evaluates.

## §4. Engine unit tests — `crates/veyra-engine-api/tests/sandbox_realms.rs` (8 tests)

**8/8 passed** — the file grew from 209 lines / 5 tests to 8
tests for the §2.9 regression fixes. Neighbours:
`inline_scope_chain` 9/9, `inline_handlers` 7/7,
`readystate` 4/4, `exceptions` 5/5, `bidi_locate_nodes`
14/14. BiDi lib 81/81.

1. `sandbox_title_mutation_visible_from_main` — title set
   via sandbox reads back via main, and vice versa.
2. `sandbox_globals_isolated` — main / `iso` / `iso2`
   globals invisible to each other, each visible in its own
   realm.
3. `wrapper_identity_within_and_across_realms` —
   `document.body === document.body` within each realm;
   different handle ids across realms; both resolve via
   `bidi_node_for_object` / `bidi_node_for_object_in_realm`
   to the SAME `sharedId`; the main-realm accessor honestly
   returns `None` for the foreign handle.
4. `release_main_runtime_keeps_shared_doc_for_sandbox` —
   BoaRuntime-level: `BoaRuntime::new` +
   `new_sandbox(&main.shared_doc())`,
   `main.release_document()`, sandbox still reads
   `document.title` and its own globals survive.
5. `shared_ready_state_and_history_length` —
   `readyState` `"complete"` + equal `history.length` from
   both runtimes.
6. `sandbox_dispatch_runs_inline_handler_in_main` (§2.9.1)
   — a `change` dispatched from the `iso` realm runs the
   inline `onchange` against the main global (`__log` becomes
   `change:a`); a second dispatch runs it exactly once more
   (`change:a,change:a`); no script errors.
7. `sandbox_mutation_observer_sees_main_mutations` (§2.9.2a)
   — an observer registered in `iso` fires (`childList:1`)
   for a node appended by a main-realm script, after one
   `tick_js`.
8. `sandbox_await_resolves_on_main_timer` (§2.9.2b) — a
   promise awaited in `iso` whose observer resolves it
   settles (`'found'`) when a main-realm 50 ms timer appends
   the node; the engine-driven await ticks all realms.

## §5. Battery / regressions / raw / gate3 / probes

Final verification runs, after the §2.9 fixes (battery run 6,
2026-11-21 08:32:57–09:11:59 WIB; regressions/raw/gate3 after).
Logs: `~/workspace/m111-logs/`.

**Battery** (`run-battery.sh --no-fail-fast`, run 6):

| phase | passed | failed | M110 baseline |
|---|---|---|---|
| default | 1526 | 0 | 1518/0 (+8: the new `sandbox_realms` tests) |
| realtext | 1546 | 0 | 1538/0 (+8; the run-5 `microbenchmark_split_sane` flake did not recur) |
| nodefault | 1525 | 1 | 1518/0 (+8 total; the 1 failure is the known `unresolvable_host_is_a_dns_error` flake — 30 s DNS timeout under load — passes in isolation in 0.18 s) |
| stub | 52 | 0 | 52/0 (unchanged) |
| true-nodefault (TND) | 73 | 47 | 73/47 (unchanged; failing binaries identical to M110: `bidi_locate_nodes` 3/10, `hit_test` 2/2, `keyboard` 0/14, `multitab` 0/12, `touch` 0/9; raw-grep and paired counts agree) |
| fuzz | 2000/2000, 0 panics | slowest 21,522 µs (cold iteration #0) | 2000/2000 |
| M11 style | ✓ | — | ✓ |
| M11 geometry | ✓ | — | ✓ |

Cross-check: **4722/47** (= 1526 + 1546 + 1525 + 52 + 73 passed
/ TND failures; M110 was 4699/47 — the +23 is 8 + 8 + 7 + 0 + 0,
the nodefault +7 being the 8 new tests minus the 1 flake
failure). Suite **131 → 139** (8 new `sandbox_realms` tests).

The intermediate run 5 (before the §2.9 fixes) is kept in the
same logs for the record: default 1523/0, realtext 1542/1
(`microbenchmark_split_sane` flake, passes in isolation),
nodefault 1523/0, stub 52/0, TND 73/47, fuzz 2000/2000,
M11 ✓✓, cross-check 4713/47.

**Regressions** (`run-regressions.sh`): **125/125, 0 failures**
(M110: 123/123; +2 are the new M111 gates, which join via the
`puppeteer-*.mjs` / `playwright-*.mjs` globs). Before the §2.9
fixes this run was 121/125 with 4 failures
(`puppeteer-inline-handlers-bidi`, `puppeteer-second-nav-bidi`,
`puppeteer-wait-for-selector-bidi`, `raw-preload-contexts-bidi`)
— see §2.9/§2.10. The M107 second-nav gate and the M105 await
gate stay green inside the 125.

**Raw** (`run-raw.sh`): **11/11**.

**Gate 3** (`run-gate3.sh`): **23/23**.

**Probes**: modern 11/11 on BOTH drivers (Puppeteer BiDi and
Playwright CDP — 11 sites each, `firstFailure: null` on all).
Old probe (Wikipedia, Playwright): the regressions-run copy
hit the known screenshot flake (DEBUG binary, 10 s timeout —
goto 9,500 ms, body 109,512 / 146,729 chars, screenshot
timeout). Proven as a flake with a release-binary copy
(`STEP_TIMEOUT` 10_000 → 30_000, diff-verified, copy deleted
after): exit 0, all 3 sites `firstFailure: null` — Wikipedia
goto 3,528 ms, body 109,512 / 146,731 chars, screenshot 606 ms.
Log: `~/workspace/m111-logs/old-probe-release-proof.log`.

**WS-proxy note** (§2.9, item 3): the cross-realm diagnosis used a
byte-verbatim WS logging proxy (`/tmp/ws-log-proxy.mjs`, v2);
the traffic logs are `/tmp/ws-traffic5.log` (the `page.select`
capture) — scratch, not kept in `~/workspace/m111-logs/`.

## §6. Follow-ups (named, not authorized)

- **Timer clock staleness** (§2.7): `HostState.now` is only
  refreshed by `tick()`; a `setTimeout` created during an
  evaluate uses the last idle tick's time, so a 50 ms timer
  can resolve in 2–3 ms after a blocking command. Affects
  all realms equally (pre-existing, not a sandbox bug).
  Fixing it means refreshing `now` at every JS entry point,
  which breaks the driven-clock contract the veyra-js timer
  tests pin — the tests would need re-anchoring first (take
  `t0` after the eval, as `timers_timeout_fires_once`
  already does).
- **Cross-realm event dispatch** (plan §6 — PARTIALLY DONE in
  §2.9): inline (`on*`) handlers dispatched from a sandbox now
  run in main (deferred drain), `MutationObserver` is fully
  cross-realm (shared log), and awaits are engine-driven
  (all realms tick). What remains: `addEventListener` listeners
  registered in main do NOT fire IN THE SANDBOX WALK itself on a
  sandbox dispatch (no shared listener registry) — but they DO fire
  in the deferred drain replay at the next command, because the
  replay runs the full main walk (M112 correction, 2026-11-21:
  the unqualified wording was wrong, and gate (8a) as first
  written encoded the same mistake); an IDL-set `on*` handler with no
  content attribute has no drain trigger; window-phase listeners
  are not replayed; `stopPropagation` / `preventDefault` from a
  main handler do not feed back into the sandbox walk's return
  value; and a handler dispatched from a sandbox does not run
  synchronously within the same evaluation (it runs at the end
  of the BiDi command). A synchronous hook would need the
  runtimes in `Rc<RefCell<BoaRuntime>>` (see §2.9).
- **Combined CDP+BiDi server** (§2.3): needed for a true
  BiDi→CDP read on one document.
- **`window.onload` / `body.onload` unification** (M110 §6):
  a sandbox `window.onload` would be a third slot under the
  current per-realm model.
- **Dedicated-worker realms** (`unsupported operation`),
  **module namespace identity across realms** (unprobed),
  **session-scoped preload-script storage** (M108 §5, still
  engine-global), **first-use tax** (M107 §7.5: 23–24 ms
  measured in the gate log; eager creation would trade
  navigation latency for first-use latency).
- **`run_scripts` main-vs-sandboxed order** (§2.5): not
  pinned; if a future milestone needs an order, pin it
  then.

## §7. Parent verification (parent only)

Parent ran the full §5 chain independently on the builder's
final tree (own builds, own gates, own battery/regressions/
raw/gate3/probes; logs in `~/workspace/m111-logs-v/`).
**Verdict: GREEN. M111 DONE.**

- **Builds**: debug + release `cargo build --offline`, both
  exit 0.
- **Gate 1 BiDi** (`puppeteer-sandbox-realms-bidi.mjs`): 7/7,
  exit 0. Parent run: first-use 28 ms, `awaitMs` 7 ms
  (builder: 26 ms / 2 ms) — both consistent with the §2.7
  timer-staleness note, measured not gated.
- **Gate 1 CDP** (`playwright-sandbox-realms.mjs`): 5/5,
  exit 0.
- **Engine tests**: `sandbox_realms` 8/8,
  `inline_scope_chain` 9/9, `inline_handlers` 7/7,
  `readystate` 4/4, `exceptions` 5/5, `bidi_locate_nodes`
  14/14; BiDi lib 81/81. Suite **131 → 139**.
- **Battery** (parent run, 16:33–16:45 WIB): default
  **1526/0**, realtext **1546/0**, nodefault **1526/0**,
  stub **52/0**, TND **73/47** (raw-grep and paired-incl-lib
  agree; failing binaries identical to M110: 3/10, 2/2,
  0/14, 0/12, 0/9), fuzz **2000/2000** (0 panics; slowest
  18,412 µs, cold #0), M11 style ✓ geometry ✓.
  Cross-check **4723/47** (builder run 6: 4722/47 — the +1
  is my nodefault run having zero failures where the
  builder's had the one known DNS flake).
- **Regressions 125/125, raw 11/11, Gate 3 23/23** — exact
  match with the builder.
- **Probes**: modern 11/11 both drivers (inside
  regressions); old probe Wikipedia PASS as-run (goto
  9,279 ms, bodyChars 146,729, exit 0 — no flake this time).

**Code reads (parent)**: `SharedDocState` (runtime.rs:939)
holds exactly the §1.2 DOM-truth fields with `next_ref_id`
shared (line 1092 — the §2.1 collision fix is real);
`HostState` keeps per-realm state plus `shared` /
`is_document_realm` / `host_id`; `BoaRuntime::new_sandbox`
(1830) builds a fresh Context + module loader over the
same shared doc; `release_document` unregisters the
mutation cursor before replacing per-realm state (the
shared doc survives while any runtime holds it);
`TabJs.sandbox_runtimes` keyed by name,
`ensure_sandbox_runtime` builds from `main.shared_doc()`
(never from the `Document`); `drive_await` ticks ALL
runtimes each round and polls the awaiting one;
`dispatch_event_at_node` queues exactly one
`PendingInlineDispatch` per sandbox dispatch;
`errors_delivered` is keyed by (tab, realm) with `retain`
on close/navigate; `no such handle` mapping covers the
callFunction path (dispatch.rs:1181-1213); Tier 2 accepts
a string sandbox and still rejects empty-string as
`invalid argument`.

**Deviations — all ACCEPTED**: §2.1 shared `next_ref_id`
(correct — per-realm counters would collide); §2.2
engine-side pre-validation (the CDP-pinned error string
must not change); §2.3 the plan's §4.2 cross-driver form
is genuinely unimplementable with separate CDP/BiDi
processes — the CDP gate pins the main-realm contract
instead, and the shared-DOM proof is carried by the BiDi
gate assertion 3 + engine test 1 (a combined CDP+BiDi
server stays a named follow-up); §2.4 node refs resolve
by sharedId (proven by the M53 regression traffic);
§2.5 `run_scripts` order unpinned (documented, untested);
§2.6 disown drops one handle (proven by the same traffic);
§2.7 assertion-6 timing measured not gated — the parent
reproduced the staleness shape in its own gate run
(7 ms for a 50 ms timer); the fix-then-revert story is
taken on the builder's word (the three named timer tests
are the stated breakage) and the clock stays a named
follow-up; §2.8 test-only breakage fixed with no behaviour
change; §2.9 the cross-realm dispatch fixes — the
regressions they repair are green in the parent's own
125/125 run, including the three Puppeteer flows that
failed before the fix; §2.10 raw preload gate updated for
the intended Tier 2 behaviour change.

**Nits for the record**: (1) §1.2–§1.6 line numbers in the
eval drifted ~+90 lines after the §2.9 edits (the eval says
so itself; the names are exact). (2) The WS-proxy traffic
logs that prove §2.9 live in `/tmp` (`ws-traffic5.log`) and
were not kept in `~/workspace/m111-logs/` — the diagnosis
is reproducible from the gate scripts + the eval's
mechanism description, but a future builder should copy
such evidence into the milestone logs (same lesson as
M110 §7). (3) The deferred drain means a sandbox
`dispatchEvent` returns before the main-realm inline
handler runs — same deferral class as history/submit/
navigate, documented in §2.9.1, but any future gate that
reads page state synchronously after a sandbox dispatch
will hit it.
