# M120 Evaluation — Dedicated worker realms

## §0. Summary

**Verdict: GREEN.** A page's `new Worker('/w.js')` now creates a
real dedicated-worker realm — its own Boa runtime on the engine,
a `DedicatedWorkerRealmInfo` over BiDi (`owners: [<window
realm>]`), and a `worker` target over CDP — and both drivers
consume it end to end: Puppeteer `page.workers()` /
`worker.evaluate()` / `WorkerCreated` / `WorkerDestroyed` /
worker-throw-as-`pageerror` / `postMessage` round-trip, and
Playwright `page.workers()` / `worker.evaluate()` (string +
function forms) / terminate. Three gates green on first
post-fix runs (Puppeteer 6/6, raw BiDi 6/6, Playwright CDP
4/4); 6 new engine tests 6/6.

Four real bugs were found by the gates / battery, not by
review, and fixed in the build (see §3.5): (1) `target_sandbox_name`
parsed `realm-worker-1` as a sandbox `realm-<tab>-<n>` and
rejected every worker evaluate/callFunction; (2) worker CDP
target ids minted from 1 collided with tab ids in the CDP
server's session map, so auto-attach silently skipped the
worker — worker target ids now mint from `1 << 40`; (3) a
worker's `Target.attachedToTarget` / `detachedFromTarget`
must be routed to the OWNING PAGE's session, not the
browser session — Playwright's frame session listens there;
(4) the M82 test pinned `MessageEvent` as absent, which
M120 deliberately adds — the test, not the engine, was
corrected.

Plan corrections, all recorded in §3.1: workers run
SAME-THREAD in `TabJs` (Boa `Context` is `!Send` — the
plan's "own thread" is refuted, proven from vendored Boa
0.22.0 source); `postMessage` Tier 1 is JSON-serializable
values only; script completion does NOT destroy the worker;
`fetch` / `importScripts` are OUT of Tier 1; nested workers
are OUT; owner is always the tab's default window realm.

## §1. What the plan asked for

- Dedicated-worker realms only (shared/service workers and
  worklets are separate milestones).
- `Worker` constructor in the page scope, `new Worker(url)`
  same-origin http(s) only; worker scope with `self`,
  `postMessage` / `onmessage` / `onerror`, timers, `console`,
  `URL`, `Event` / `CustomEvent` / `MessageEvent`, `crypto`,
  `close()`.
- BiDi: `script.getRealms {type: "dedicated-worker"}` lists
  the worker with `owners: [<window realm>]`; `evaluate` /
  `callFunction` / `disown` route by `{realm:
  "realm-worker-<n>"}`; `script.realmCreated` (with backfill
  on subscribe) / `script.realmDestroyed`; `createRealm`
  with `type: "dedicated-worker"` keeps refusing, with an
  honest message.
- CDP: `Target.targetCreated` (`type: "worker"`) → auto-attach
  → `attachedToTarget` → `Runtime.executionContextCreated`
  on the worker session; `Runtime.evaluate` /
  `Runtime.callFunctionOn` routed to the worker runtime;
  worker errors as `Runtime.exceptionThrown` on the worker
  session.
- Gates: Puppeteer BiDi, raw BiDi, Playwright CDP; engine
  tests in `crates/veyra-engine-api/tests/worker_realms.rs`.

## §2. The probes

Pre-fix probes (all confirmed, §2 of the plan — probe
scripts + logs in `~/workspace/m120-logs/`):

- `typeof Worker` = `"undefined"`; `new Worker('/w.js')`
  throws `ReferenceError: Worker is not defined`.
- `script.createRealm {type: "dedicated-worker"}` →
  `unsupported operation`, `"dedicated-worker realms are
  not supported (Veyra has no worker realms)"`.
- `script.getRealms {type: "dedicated-worker"}` →
  `{"realms": []}`.
- `script.evaluate {target: {realm: "realm-1-99"}}` →
  `invalid argument`, `"target.realm is not a registered
  Veyra realm: \"realm-1-99\""`.
- Unfiltered `getRealms` types `["window","window"]`;
  Puppeteer `page.workers()` count 0; Playwright CDP
  `page.workers()` count 0.

Spec re-verified from the live W3C BiDi editor's draft
(crawled 2026-11-22 03:43 UTC): §7.6.3.11
`DedicatedWorkerRealmInfo` (`owners` REQUIRED, exactly one
item); §7.6.3.21 `Target` = `ContextTarget` / `RealmTarget`;
§7.6.5.2 `realmCreated` backfill priority 2; §7.6.5.3
`realmDestroyed` on worker event-loop destruction.
`createRealm` has ZERO matches in the live spec — it does
not exist in the WD; Veyra's `script.createRealm` is a
Veyra extension (M107), so `createRealm` with `type:
"dedicated-worker"` keeps refusing.

Puppeteer 25.18.1 consumption verified from vendored files:
`bidi/core/Realm.js` — `WindowRealm.#initialize` creates a
`DedicatedWorkerRealm` only when `info.type ===
'dedicated-worker'` AND `info.owners.includes(this.id)`;
`bidi/Realm.js` — worker exceptions surface as the page's
`pageerror` via `log.entryAdded`. Playwright 1.65.0 CDP
path verified from vendored `coreBundle.js`:
`attachedToTarget` with `type === "worker"` →
`_initializeWorker` → `Runtime.executionContextCreated`
on the worker session.

Two gate-time findings that belong here, not in §3.5
alone — both are driver behavior, verified from vendored
driver source, not Veyra bugs:

- Puppeteer's `Worker.url()` IS the realm's `origin`
  (`BidiWebWorker` calls `super(realm.origin)` — the WD's
  `DedicatedWorkerRealmInfo` carries no script URL). The
  Puppeteer gate asserts the origin, not `/w.js`.
- Playwright's worker attach/detach lives on the PAGE's
  frame session (`_FrameSession._onAttachedToTarget` /
  `_onDetachedFromTarget`), which enables auto-attach on
  itself — a worker `attachedToTarget` delivered to the
  browser session never reaches it. See §3.5(3).

## §3. What was built

### §3.1 Design decisions (settled during the build)

- **Same-thread, not own-thread (plan correction).** Boa
  0.22.0's `Context` holds `host_hooks: Rc<dyn
  HostHooks>` (`boa_engine-0.22.0/src/context/mod.rs:119`),
  so `BoaRuntime` is `!Send` — a worker cannot run on its
  own thread. Workers live in `TabJs` beside the main and
  sandbox runtimes and are ticked by `Engine::tick_js`
  like sandboxes. A worker's long script blocks the engine
  exactly like a page script — honest limitation.
- **`postMessage` Tier 1: JSON-serializable values only.**
  Sender `JSON.stringify`s, receiver `JSON.parse`s; values
  that stringify to `undefined` (`undefined`, functions,
  symbols) throw `TypeError` naming the boundary.
  Structured clone is out of scope.
- **Owner is ALWAYS the tab's default window realm
  (`realm-<tab>`)**, whatever realm of the tab created the
  worker (the engine can only compute that id;
  sandbox-owned workers are a Tier 2 refinement).
- **Script completion does NOT destroy the worker** (plan
  §3.1's "script completes / close()?" is wrong — a classic
  worker's event loop persists for timers/messages);
  destroy only on `terminate()` / `close()` / navigation.
  A script that throws at load still creates the realm;
  the throw is recorded in the worker runtime's
  `script_errors` and surfaces as the page's `pageerror`
  via the actor's per-realm error diff. A script that
  cannot be FETCHED never creates a realm — the `Worker`
  object gets an `error` event instead.
- **`fetch` and `importScripts` are OUT of Tier 1**; also
  out: `window` / `document` / DOM, XHR, WebSocket,
  storage, `location`, `navigator`, `performance`.
- **Nested workers OUT of Tier 1**: no `Worker`
  constructor in the worker scope (ReferenceError there).
- **`data:` and non-http(s) worker URLs → honest
  `TypeError`** at construction (Tier 1 is same-origin
  http(s) only).
- **Backfill-on-subscribe was built** (none existed even
  for sandboxes): it queries the ENGINE
  (`actor.list_targets` → worker targets) and registers
  on demand, not from a pre-populated registry.
- **Worker errors between commands** travel through the
  actor's post-command drain (`TargetEvent::
  WorkerScriptErrors` / `WorkerConsole` with per-worker
  watermarks).
- **CDP worker target ids** are engine-minted u64s in a
  separate map, resolved by map membership — no range
  hack for resolution. (The id SPACE is partitioned from
  tab ids — see §3.5(2) — which is a different thing:
  partition, not resolution-by-range.)

### §3.2 veyra-js — `crates/veyra-js/src/worker_bindings.rs` (new, 1329 lines)

Module doc states the design + Tier 1 boundaries.
`WorkerState` / `WorkerData` (page-side host object, WS
pattern, `__worker_<id>` in `__veyra_refs`, `listeners` +
`on_handlers`, `terminated`); `Worker` constructor
(resolves URL via `resolve_url_input`, http(s)-only,
queues `WorkerAction::Create { url, host_ref }`);
`postMessage` (JSON-only, queues into
`worker_inbound[worker_id]` or `worker_pending_by_host
[host_ref]` when not yet created; terminated → silent
no-op); `terminate()` (queues `TerminateHost`, or drops
the pending Create when never started);
`addEventListener` / `removeEventListener` /
`dispatchEvent` + `onmessage` / `onerror` accessors on
the proto; `MessageEvent` constructor + `make_message_event`
(plain object, proto = `__message_event_proto`, own `data` /
`origin` props; `MessageEventData` unit struct as
native-data marker, `SelectionData` pattern — no `BoaValue`
in native data); `install_worker` + `install_message_event`
(page global); `install_worker_globals` (worker scope:
`__veyra_refs` root, `self`, `console`, `URL`, `Event` /
`CustomEvent` / `MessageEvent`, `crypto`, global
`addEventListener` / `removeEventListener` /
`dispatchEvent` over `window_listeners`, `onmessage` /
`onerror` IDL, worker `postMessage` / `close()`, timers);
`bind_worker` (stores engine id + moves pending messages
into inbound), `fail_worker` (marks terminated + dispatches
`error` event with `message` prop),
`dispatch_worker_message` (page side),
`dispatch_worker_inbound` (worker-side tick delivery via
`dispatch_event_at_window_local`), `call_worker_onerror`
(dispatches `error` event at worker global).

`crates/veyra-js/src/runtime.rs`: `WorkerAction` enum
(`Create { url, host_ref }`, `Terminate { worker_id }`,
`TerminateHost { host_ref }`) after `NavigateAction`
(:909); `SharedDocState` fields `worker_actions`,
`worker_inbound`, `worker_outbound`,
`worker_pending_by_host` (:1091–1118, init :1236–1238);
`HostState.worker_id: Cell<Option<u64>>`;
`BoaRuntime::new_worker(shared)` (js impl) + stub
`new_worker` (stub impl); shared-impl `worker_id()`,
`set_worker_id()`, `take_worker_actions()`,
`take_worker_outbound()`; js-impl `bind_worker`,
`fail_worker`, `dispatch_worker_message`,
`call_worker_onerror`, `has_worker_object`,
`drop_pending_worker_create`; `tick` worker-inbound poll
after `poll_ws_inbound`.

`crates/veyra-js/src/bindings.rs`: `EventState` gained
`target_worker_id` / `current_target_worker_id` (:170,
:172) + `wrap_event` `target` / `currentTarget`
resolution (:4179, :4220); `install_globals` calls
`worker_bindings::install_worker` +
`install_message_event` after `install_web_socket`
(:8164–8165). `crates/veyra-js/src/lib.rs`: `mod
worker_bindings;` (js-gated) + `WorkerAction` exported.

### §3.3 Engine — `crates/veyra-engine-api/src/lib.rs` + `bidi_nodes.rs`

- `TabJs.worker_runtimes: HashMap<u64, WorkerRuntime>`
  (:179); `WorkerRuntime { runtime, url, target_id,
  onerror_reported }` (:246); `WorkerEvent` enum
  (`Created` / `Destroyed`, both carrying `target_id`
  because the worker record is gone by drain time)
  (:260); `WorkerInfo { tab_id, worker_id, target_id, url,
  browser_context_id }` (:295);
  `WORKER_TARGET_ID_BASE: u64 = 1 << 40` (:286).
- Engine fields: `worker_events`, `next_worker_id` (from
  1), `worker_target_ids`, `next_worker_target_id` (from
  `WORKER_TARGET_ID_BASE`), `worker_hosts` (worker id →
  (tab, host ref); survives `terminate()` so a message
  posted before terminate is still delivered; pruned on
  navigation/tab close).
- Methods: `take_worker_events()` (:2959), `workers()`
  (:2970), `resolve_worker_target()` (:3007),
  `console_logs_in_worker` / `script_errors_in_worker`
  (:3014, :3028), `with_worker_object` (:3051),
  `fail_worker_on_tab` (:3078), `create_worker` (:3102 —
  same-origin via `veyra_js::same_origin`, fetch via
  `ResourceLoader::fetch` kind Script,
  `BoaRuntime::new_worker(&shared)` from `main.shared_doc
  ()`, eval (load throw recorded, realm still created),
  insert + target/host maps + `bind_worker` on the owning
  runtime + `WorkerEvent::Created` with owner
  `realm-<tab>`; fetch/same-origin failure →
  `fail_worker` + returned error), `terminate_worker`
  (:3201), `kill_workers_of_tab` (:3225),
  `drain_worker_actions` (:3269 — loop like the history
  drain, a `Create`'s worker script may queue `Terminate`
  via `close()`; `TerminateHost` resolves host ref → live
  worker via `worker_hosts` scan, else drops the pending
  `Create`), `drain_worker_outbound` (:3326),
  `report_worker_errors` (:3354 — M96 watermark
  `onerror_reported` diff → `call_worker_onerror` per new
  error), `evaluate_js_in_worker` (:3388) /
  `evaluate_js_awaited_in_worker` (:3414) /
  `drive_await_worker` (:3445) / `call_function_in_worker`
  (:3498 — `NodeSharedId` in `this`/args → honest `"node
  references are not available in worker realms"`;
  object handles pre-validated via `object_exists`,
  foreign id → `"no such handle: {id}"`) /
  `serialize_object_in_worker` (:3576).
- Wiring: `after_js_for_in_realm` drains worker actions +
  outbound BEFORE the submit/navigate drains (a `new
  Worker()` in the same entry point as a navigation must
  still start before the navigation kills it);
  `setup_js_for` Phase 2 calls `kill_workers_of_tab`
  BEFORE removing the old `TabJs`; `drop_tab_js` calls it
  first; `tick_js` ticks worker runtimes + diffs worker
  `onerror` per worker before `after_js_for`;
  `refresh_js_clocks` covers worker runtimes.
- `crates/veyra-engine-api/src/bidi_nodes.rs`:
  `bidi_disown_in_worker` (:703) mirroring
  `bidi_disown_in_realm` (sharedId disown identical;
  handle checked against the worker runtime's
  `object_exists`; known non-node handle is a
  mapping-only no-op).

### §3.4 Actor + CDP server — `crates/veyra-devtools`

- `actor.rs`: `TargetEvent` variants `WorkerCreated` /
  `WorkerDestroyed` / `WorkerScriptErrors` /
  `WorkerConsole` (:247–287 — the log events carry
  `tab_id` / `worker_id` so the BiDi server can register
  the realm on demand; `url` is the worker script URL
  for the CDP `exceptionDetails` fallback);
  `broadcast_worker_events` (lifecycle first from
  `take_worker_events`, then per-live-worker error +
  console tails against per-worker watermarks);
  `EngineCommand` variants `EvaluateWorker` (:520),
  `CallFunctionOnWorker` (:530), `BidiDisownWorker`
  (:543), `SerializeObjectWorker` (:608),
  `ResolveWorkerTarget` (:377); actor methods
  `evaluate_worker` / `call_function_on_worker` /
  `bidi_disown_worker` / `serialize_object_worker` /
  `resolve_worker_target`; `evaluate_on_worker` /
  `call_function_on_worker` fns (same tab-switch +
  console/error accounting keyed by worker id;
  `navigated` / `same_document_url` always `None`;
  watermarks are the SAME maps
  `broadcast_worker_events` reads, so an error consumed
  here is never re-broadcast); `serialize_object_worker_tab`
  fn. Wiring: watermark maps in `engine_thread_main`;
  `broadcast_worker_events` at the end of the `Ok(cmd)`
  arm and in the `Err(Timeout)` arm after the per-tab
  network drain; `ListTargets` appends worker targets
  after pages; `target_info_for` checks workers first
  via `resolve_worker_target`.
- `protocol.rs`: `TargetInfo::worker(target_id, url,
  attached, browser_context_id)` (:195) — `kind:
  "worker"`, `title` = script URL, context = owning
  page's context.
- `server.rs`: `Session.is_worker` (set in
  `attach_session` from `target.kind == "worker"`);
  `Target.setAutoAttach` attaches page AND worker
  targets; `created_texts` helper (discovery-gated
  `targetCreated` + auto-attach for `page` or `worker`,
  :4636); `worker_created_texts` (:4686 — see §3.5(3));
  `worker_parents: HashMap<u64, u64>` (:1059 — worker
  target id → owning tab id, for the detach path);
  `WorkerCreated` arm builds `TargetInfo::worker` and
  reuses the helper; `Destroyed` arm merged via
  or-pattern (`Destroyed | WorkerDestroyed`) + the
  page-session `detachedFromTarget` copy (§3.5(3));
  `WorkerScriptErrors` / `WorkerConsole` arms: the
  worker's session(s) on this connection emit
  `Runtime.exceptionThrown` / `Runtime.consoleAPICalled`
  via the existing `exception_event_texts` /
  `console_event_texts`; `worker_target(&session_key)`
  async helper (is_worker fast path, then
  `actor.resolve_worker_target` — the actor is the
  authority, no local map); `maybe_add_return_value_worker`
  (mirror using `serialize_object_worker`);
  `Runtime.evaluate` / `Runtime.callFunctionOn`: worker
  sessions route to `actor.evaluate_worker` /
  `call_function_on_worker`; object results skip the
  node-subtype check for workers and serialize via the
  worker variant.

### §3.5 Four bugs the gates found (fixed in the build)

1. **`target_sandbox_name` rejected worker targets.**
   `script.callFunction` (and `evaluate`) calls
   `target_sandbox_name` before `target_worker`; the
   sandbox resolver split `realm-worker-1` on `-` and
   parsed `"worker"` as a tab id → `invalid argument
   target.realm is not a Veyra realm`. Fix: the resolver
   returns `Ok(None)` early for `realm-worker-*`
   (`dispatch.rs`, in `target_sandbox_name`). Found by
   the Puppeteer gate's first `worker.evaluate()` call.
2. **Worker CDP target ids collided with tab ids.**
   `next_worker_target_id` started at 1, so the first
   worker's target id was `1` — the default page tab's
   id. The CDP server keys sessions by the raw u64 target
   id, so `created_texts`' dedup (`any(|s| s.target_id ==
   Some(target_id))`) saw the page-1 session and skipped
   the worker auto-attach entirely (proven by a raw-CDP
   probe: `targetCreated` arrived, no `attachedToTarget`
   followed). Fix: `WORKER_TARGET_ID_BASE = 1 << 40`
   (`lib.rs:286`, init :924) — worker target ids mint
   from there upward. Resolution stays map-based
   (`resolve_worker_target`); the base only partitions
   the id space so a worker session can never be mistaken
   for a tab session (any session command on a worker
   session that doesn't branch on worker would now fail
   with "no such target" instead of silently acting on
   tab 1).
3. **Worker attach/detach must route to the owning page's
   session.** After fix (2) the raw probe showed the full
   chain (`targetCreated` → `attachedToTarget` →
   `Runtime.executionContextCreated`), but Playwright's
   `page.workers()` stayed empty: its `_FrameSession`
   listens for `attachedToTarget` on the PAGE session
   (vendored `coreBundle.js`, `_FrameSession.
   _onAttachedToTarget` — it also enables auto-attach on
   itself), and the browser-session copy never reaches it.
   Fix (`server.rs`): `worker_created_texts` (:4686)
   emits `Target.attachedToTarget` via
   `CdpEvent::for_session` to each page session of the
   owning tab (falling back to the browser-session shape
   only when the page has no session on the connection —
   a raw client holding only the browser session still
   sees the attach); the `Destroyed` arm emits the
   session-scoped `Target.detachedFromTarget` copy the
   same way, using `worker_parents` (worker target id →
   owning tab id, :1059) recorded at attach time.
4. **M82 test pinned `MessageEvent` as absent; M120 adds
   it.** The battery's default phase failed
   `websocket_present_and_shape`
   (`crates/veyra-js/tests/websocket.rs:77`), which
   asserted `typeof MessageEvent === 'undefined'` — an
   M82 Tier-1 boundary that M120 deliberately supersedes:
   the worker `postMessage` API needs the constructor
   (the page-side `onmessage` handler receives a
   `MessageEvent`; the worker scope constructs one).
   M112 precedent — the test, not the engine, is
   corrected: the assertion is now
   `typeof MessageEvent === 'function'` plus
   `new MessageEvent('message', {data: 'x'}).data === 'x'`;
   `CloseEvent` is still asserted absent. Isolated
   re-run after the correction: 1/1 ok (§5).

### §3.6 BiDi dispatch — `crates/veyra-bidi/src/dispatch.rs` + `server.rs`

- `server.rs`: `WorkerRegistry` (:243 — `entries:
  HashMap<u64 /*CDP target id*/, (u64 /*tab*/, u64
  /*worker*/)>`, `by_realm: HashMap<String, u64>`,
  `next_n: u64`; `get_or_create` idempotent by target
  id, realm `realm-worker-<n>`; `realm_for_target`,
  `realm_for_worker`, `by_realm`, `by_target`,
  `workers_of` in registration order, `remove`
  first-wins); `ServerState.worker_realms:
  Mutex<WorkerRegistry>` field + init at both
  construction sites.
- `dispatch.rs`: `realm_info_for_worker` (:899) —
  `{realm, origin, type: "dedicated-worker", context,
  owners: [owner]}` (WD §7.6.3.11 shape, same flat
  shape as the window `realm_info_for` — no
  `browserContext` field, matching the window helper);
  `target_worker` (:718); `backfill_workers` (:751 —
  `actor.list_targets` → kind `"worker"` →
  `resolve_worker_target` → `get_or_create`; owner
  always `realm-<tab>`; idempotent);
  `parse_script_target` worker branch (unregistered →
  `invalid argument` "target.realm is not a registered
  Veyra realm"); `script_get_realms` rewritten — `type`
  filter: `"window"` = window + sandbox only,
  `"dedicated-worker"` = workers only, absent = all,
  anything else = empty list; backfills workers first
  when workers are wanted; tab loop filters `kind ==
  "page"` only.
- `script_evaluate` / `script_call_function`: worker
  routing via `target_worker` → `actor.evaluate_worker`
  / `call_function_on_worker`; object results via
  `object_result_forms_worker` (:1341) /
  `maybe_serialize_result_worker` (:1020) — no node
  check (a worker has no DOM nodes); console/error
  events stamped with the worker realm id (backfill
  first if somehow unregistered, rather than stamping
  with the window realm). `is_host_error` gains the
  worker host errors (`"node references are not
  available in worker realms"` + `"no such worker: "`
  prefix) so a node reference passed to a worker
  callFunction is `invalid argument`, not a JS
  exception result.
- `script_disown`: worker routing →
  `actor.bidi_disown_worker`.
- `script_create_realm` dedicated-worker: still
  `unsupported operation`, message changed from "Veyra
  has no worker realms" (now false) to "dedicated-worker
  realms cannot be created with script.createRealm
  (workers are created with new Worker())".
- `session_subscribe` is now async and backfills:
  subscribing to `script.realmCreated` (or the `script`
  module) returns one `realmCreated` event per live
  worker (flat `RealmInfo` params, like the `Created`
  arm — NOT wrapped in `{"realm": ...}`; Puppeteer reads
  `info.type` / `info.realm` straight off the params, and
  the first draft of the backfill wrapped them, which
  would have made Puppeteer drop the worker).
- `target_event_to_bidi_events` worker arms:
  `WorkerCreated` → register + `realmCreated` (gated by
  `wants_event`); `WorkerDestroyed` → `realmDestroyed` +
  `registry.remove` (the tab `Destroyed` arm must NOT
  drop worker entries — the engine emits
  `WorkerDestroyed` before any tab `Destroyed`);
  `WorkerScriptErrors` / `WorkerConsole` →
  `log.entryAdded` via `errors_to_log_events` /
  `console_to_log_events` with `source.realm` = worker
  realm id (register on demand via `get_or_create` when
  unregistered — the events carry tab/worker ids for
  exactly this).

## §4. Gates

All three gates run a local `node http` fixture server
(`/page` + `/w.js` same-origin, `/bad.js` for the
throwing worker) and spawn the debug binary themselves.

### §4.1 Puppeteer BiDi — `crates/veyra-bidi/tests/client/puppeteer-worker-realms-bidi.mjs` — 6/6, exit 0 (`gate1-puppeteer-worker.log`)

- `workers-listed`: `page.workers()` lists one worker
  (url = origin — see §2).
- `worker-created`: `WorkerCreated` fired once.
- `worker-evaluate`: `worker.evaluate(() =>
  self.__mark)` → 42.
- `worker-created-destroyed`: after `w.terminate()`,
  `WorkerDestroyed` fired, `page.workers()` empty.
- `worker-error-pageerror`: the throwing worker surfaces
  as a page `pageerror` (`Error: boom-worker
  (http://127.0.0.1:…/bad.js:1:7)` — script URL +
  position included).
- `postmessage-roundtrip`: `w.postMessage('ping')` →
  `'echo:ping'` on `w.onmessage`.

First run was 2/6: the `target_sandbox_name` bug
(§3.5(1)) broke `worker.evaluate`, and the gate's own
`workers-listed` assertion compared against the full
script URL instead of the origin (§2). Both fixed;
re-run 6/6.

### §4.2 Raw BiDi — `crates/veyra-bidi/tests/client/raw-worker-realms-bidi.mjs` — 6/6, exit 0 (`gate1-raw-worker.log`), registered in `run-raw.sh` (raw 12 → 13)

- `getrealms-worker`: one entry, `type ===
  "dedicated-worker"`, `owners === [windowRealm]`
  (exactly one), `context === <tab>`.
- `evaluate-worker-realm`: `self.__mark` → 42.
- `callfunction-worker-realm`: `() => self.__mark +
  1` → 43.
- `backfill`: unsubscribe + re-subscribe emits 2
  `realmCreated` (2 live workers).
- `realm-destroyed`: `terminate()` emits
  `script.realmDestroyed` for the worker realm;
  `getRealms` drops it.
- `createrealm-worker-rejected`: `unsupported
  operation` with the new message.

First run was 5/6: the gate picked the blank default
tab's window realm (`realm-1`) instead of the created
tab's (`realm-2`) for the `owners` check — gate bug,
not engine; fixed to filter by `context === ctx`.

### §4.3 Playwright CDP — `crates/veyra-devtools/tests/client/playwright-worker-cdp.mjs` — 4/4, exit 0 (`gate1-playwright-worker.log`)

- `workers-listed`: `page.workers()` lists one worker,
  url = the full script URL (`…/w.js` — the CDP path
  carries the real URL, unlike BiDi).
- `worker-evaluate`: `() => self.__mark` → 42.
- `worker-evaluate-function`: `(x) => x * 2` with arg
  21 → 42.
- `worker-terminated`: `page.workers()` empty after
  `w.terminate()`.

First runs were 0/4 twice: the target-id collision
(§3.5(2)) then the page-session routing (§3.5(3)).
Both fixed; re-run 4/4. A raw-CDP probe
(`probe-cdp-worker.mjs`, logs `probe-cdp-worker.log` /
`probe-cdp-worker2.log`, copy deleted after running)
proved each stage: `targetCreated` → `attachedToTarget`
→ `Runtime.executionContextCreated` on the worker
session.

## §5. Verification tallies (builder runs; parent verifies independently)

- Builds debug + release: exit 0; warnings = the same 3
  pre-existing (`bindings.rs:893/914`, `observer.rs:215`
  — line numbers shifted from the plan's 884/905 by the
  new `EventState` fields).
- Gate 1 BiDi: Puppeteer **6/6 exit 0** (§4.1); raw
  **6/6 exit 0** (§4.2).
- Gate 1 CDP: Playwright **4/4 exit 0** (§4.3).
- Engine: `worker_realms` **6/6**.
- Battery (2026-11-22, `~/workspace/m120-logs/`, default 18 min 10 s,
  realtext 19 min 26 s, nodefault 18 min 13 s; full battery
  04:39–05:35 UTC): default **1556 passed / 1 failed**,
  realtext **1576/1**, nodefault **1556/1**, stub **52/0**,
  true-nodefault **73/47** (the pre-existing js-dependent
  baseline, exit 101 expected), fuzz **2000/2000** (0 panics,
  slowest 27,741 µs #0), M11 style + geometry hash tests
  **✓✓** (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged`). Cross-check as-run
  **4813/47**.
  - The 1 default failure is `websocket_present_and_shape`
    (§3.5(4), corrected test; isolated re-run
    `flake-websocket-rerun.log`: 1/1 ok, 0.07 s).
  - The 1 realtext + 1 nodefault failure is the standing
    DNS flake `unresolvable_host_is_a_dns_error` (30 s
    timeout under battery load; isolated re-run
    `flake-dns-rerun.log`: 1/1 ok, 0.20 s).
  - Effective tallies after the two proven corrections:
    default **1557/0**, realtext **1577/0**, nodefault
    **1557/0**; cross-check **4816/47** (+18 vs M119 =
    6 new engine tests × 3 phases — exactly the
    `worker_realms` delta, nothing else moved).
  - One runtime restart interrupted the first regressions
    run at 46/136 scripts (no final tally); re-ran from
    scratch per the standing rule — never tally a partial
    run.
- Regressions: **136/136, fail 0** (`regressions.log`,
  `REGRESSIONS: pass=136 fail=0`); 134 → 136 = the two
  new worker gates, both passing inside the suite.
- Raw: **13/13, fail 0** (`raw.log`), including the new
  `raw-worker-realms-bidi.mjs` (12 → 13).
- Gate 3: **23/23, fail 0** (`gate3.log`, 6 CDP + 17 BiDi).
- Probes 11/11 both drivers: modern probes
  (`reg-playwright-modern-probe.mjs.log`,
  `reg-bidi-puppeteer-modern-probe-bidi.mjs.log`) —
  **11/11 each**: react-dev, vuejs-org, nextjs-org,
  svelte-dev, angular-dev, todomvc, web-dev, mdn,
  example, wikipedia, hackernews, every step ok on both
  drivers.
- Old probe 3/3 as-run: the debug-binary run
  (`reg-playwright-probe.mjs.log`) got example ✓,
  hackernews ✓, wikipedia ✗ — screenshot timed out at
  the 10 s step timeout (the standing Wikipedia gate
  flake). Proof run with the release binary + 30 s
  timeout (`probe-wiki-proof.log`, copy diff-verified
  and deleted): **3/3** — wikipedia goto 3,158 ms,
  innerText 109,512, textContent 146,729 (in the
  M82–M119 proof range).

## §6. Follow-ups (named, not authorized)

- Shared workers, service workers (multi-context, no
  `owners`, registration lifecycle), worklets.
- `importScripts` / `fetch` in the worker scope (Tier 1
  leaves them out — §3.1).
- Nested workers (Tier 1 leaves them out — §3.1).
- Worker network logs (Puppeteer 25.18.0 #15798 — fetch
  from a worker surfacing as page network events).
- Sandbox-owned workers: owner is always the tab's
  default window realm today; a worker created from a
  sandbox realm should report that sandbox as its owner
  (Tier 2 refinement).
- Manual `Target.attachToTarget` on a worker target does
  not fill `worker_parents`, so its `detachedFromTarget`
  has no page-session copy (the browser-session copy
  still goes out) — only the auto-attach path routes the
  detach.
- Sync delivery, combined CDP+BiDi server (the rest of
  the chain).

## §7. [PARENT — verified independently 2026-11-22 ~13:40 WIB]

**Verdict: GREEN.** M120 ships dedicated worker realms end
to end on both automation paths, and every number below is
from the parent's own runs, not the builder's logs.

**§7.1 Gates — re-run by the parent, all green.** Engine
`worker_realms` **6/6** (0.32 s). Puppeteer BiDi
`puppeteer-worker-realms-bidi.mjs` **6/6 exit 0**
(workers-listed count=1 url=origin, worker-evaluate
mark=42, destroyed=1 left=0, pageerror
`Error: boom-worker (…/bad.js:1:7)`, postmessage
`echo:ping`). Raw BiDi `raw-worker-realms-bidi.mjs` **6/6
exit 0** — the load-bearing shape confirmed directly in
the output: `workerRealm={"context":"2",
"origin":"http://127.0.0.1:41663","owners":["realm-2"],
"realm":"realm-worker-1","type":"dedicated-worker"}`,
backfill=2, `createrealm-worker-rejected` with the new
honest message. Playwright CDP
`playwright-worker-cdp.mjs` **4/4 exit 0** (workers-listed
url=`…/w.js`, evaluate 42, function-form 42, terminated
left=0).

**§7.2 Code reads — the four §3.5 fixes and the plan
correction all check out from the source.**
(1) `target_sandbox_name` (`dispatch.rs:674`) returns
`Ok(None)` early when the realm starts with `worker-`,
with the comment naming the routing; `target_worker`
(:718) resolves `realm-worker-<n>` via the
`WorkerRegistry`. (2) `WORKER_TARGET_ID_BASE: u64 = 1 <<
40` (`lib.rs:286`, init :924). (3) `worker_created_texts`
(`devtools server.rs:4686`) emits `attachedToTarget`
via `CdpEvent::for_session` to each page session of the
owning tab, falling back to the browser-session shape
only when the page has no session — exactly the
Playwright frame-session shape the eval §2 documents.
(4) The M82 `MessageEvent` test correction
(`websocket.rs:77`) asserts `typeof MessageEvent ===
'function'` plus a constructor round-trip, keeps
`CloseEvent` asserted absent, and carries the M112
precedent comment — the test, not the engine, was
corrected, and the correction is honest: the worker
`postMessage` API needs the constructor. The
same-thread correction (§3.1) is proven from the
vendored Boa source, not taken on trust:
`boa_engine-0.22.0/src/context/mod.rs:119` —
`host_hooks: Rc<dyn HostHooks>` — `Rc` is `!Send`, so
a worker cannot own a thread; the plan's "own thread"
was refuted, not merely inconvenient. The backfill
subscribe shape (§3.6) is in `dispatch.rs:318-335`.

**§7.3 Battery — parent run, zero flakes.** Default
**1557/0**, realtext **1577/0**, nodefault **1557/0**,
stub **52/0**, true-nodefault **73/47** (the pre-existing
js-dependent baseline, exit 101 expected), fuzz
**2000/2000** (0 panics, slowest 34,279 µs #0 — slower
than the builder's 27,741 µs, a timing number under a
different load, not a regression), M11 style +
geometry hash tests **✓✓**. Cross-check **4816/47** —
identical to the builder's effective number, and the
+18 vs M119 (4798) is exactly 6 new engine tests × 3
phases. Unlike the builder's as-run (one websocket
failure now explained by the corrected test, one DNS
flake), the parent run had NO failures at all in the
three main phases — the corrected test and the DNS
flake both pass here, so no isolated re-runs were
needed.

**§7.4 Regressions / raw / Gate 3 / probes — parent
run.** Regressions **136/136, fail 0** (11 min 18 s).
Raw **13/13, fail 0** (including the new
`raw-worker-realms-bidi.mjs`). Gate 3 **23/23, fail 0**.
Modern probes **11/11 both drivers** inside the
regression run. Old probe **3/3 as-run** (no proof run
needed this time — the debug binary did it):
hackernews goto 1,714 ms, wikipedia goto 8,122 ms,
innerText 109,512, textContent 146,729.

**§7.5 Deviations accepted.** (1) Same-thread workers
(plan said own thread) — proven impossible from Boa
(see §7.2); the honest limitation (a long worker
script blocks the engine like a page script) is
recorded in §3.1. (2) `createRealm` with
`type: "dedicated-worker"` still refuses — correct:
`createRealm` has zero matches in the live WD (M107
established it is a Veyra extension), and the new
message tells the caller the real path (`new
Worker()`). (3) `postMessage` JSON-only, `fetch` /
`importScripts` out, nested workers out, owner always
the tab's default window realm — all Tier-1 scope
decisions, named in §3.1 and §6, not silent
narrowing. (4) Script completion does NOT destroy the
worker — the plan's "script completes / close()?" was
wrong about the classic-worker lifecycle; the fix is
right.

**§7.6 Process note.** The parent's battery driver
copies came from the BUILDER's `m120-logs/` (the
builder added the raw run), `L=` updated to
`m120-logs-v` in all four drivers, diffed identical
apart from `L=` before the first run. No `L=` incident
this milestone.

## §8. Logs

- Builder logs: `~/workspace/m120-logs/` (drivers copied
  from `~/workspace/m119-logs-v/`, `L=` updated to
  `m120-logs` in every driver, diffed identical apart
  from `L=`).
- Gate logs: `gate1-puppeteer-worker.log`,
  `gate1-raw-worker.log`, `gate1-playwright-worker.log`;
  probe logs: `probe-cdp-worker.log`,
  `probe-cdp-worker2.log` (+ `probe-cdp-worker.mjs`,
  the scratch probe).
- Pre-fix probe scripts + logs: `probe-pre-*.mjs`,
  `probe-engine-pre.log`, `probe-gate-pre-bidi.log`,
  `probe-gate-pre-cdp.log`, `probe-errname.mjs`,
  `probe-errname.log`.
- Suite logs: `battery-progress.txt`,
  `battery-{default,realtext,nodefault,stub,
  true-nodefault,m11-style,m11-geometry}.log`,
  `fuzz.log`, `regressions.log` + `reg-*.log` (136),
  `raw.log`, `gate3.log`.
- Flake proofs: `flake-websocket-rerun.log` (corrected
  MessageEvent test, 1/1), `flake-dns-rerun.log`
  (isolated DNS flake, 1/1), `probe-wiki-proof.log`
  (old probe 3/3, release binary + 30 s timeout).

