# M50 — Request interception (Fetch domain): evaluation

Milestone M50: request interception — CDP `Fetch` domain (`Fetch.enable` /
`Fetch.disable` / `Fetch.requestPaused` / `Fetch.continueRequest` /
`Fetch.fulfillRequest` / `Fetch.failRequest`) plus the two `Network` methods
Playwright's restore path needs (`Network.setCacheDisabled`,
`Network.clearBrowserCache`). Contract: `docs/M50_PLAN.md`.

## §1 — Design (as built)

### §1.1 — What the driver actually needs (re-verified from playwright-core 1.65.0)

The plan's §0 summary was re-verified against `coreBundle.js` before building;
three of its claims needed sharpening, one needed correcting:

1. **Enable is exactly as planned.** `_updateProtocolRequestInterceptionForSession`
   (offset 1919425) sends `Network.setCacheDisabled { cacheDisabled: enabled }`
   plus, when enabled, `Fetch.enable { handleAuthRequests: true, patterns: [{ urlPattern: "*", requestStage: "Request" }] }`,
   awaited via `Promise.all`. Disable sends `Fetch.disable` (+
   `setCacheDisabled { false }`). `clearCache()` sends `setCacheDisabled { true }`,
   then `setCacheDisabled { false }` only when interception is NOT enabled,
   then `Network.clearBrowserCache`.
2. **Playwright never sends per-route patterns.** The `Fetch.enable` pattern is
   always the single catch-all `*`. Per-route URL matching happens
   driver-side (`_onRequest` → the page's registered routes). The server's
   pattern matching therefore matters for raw CDP clients (Gate 2) and for
   correctness, but Playwright exercises only the catch-all path.
3. **A pause arriving before `requestWillBeSent` does NOT hang the driver — it
   is buffered** (`_onRequestPaused`, offset 1923025: no buffered willBeSent
   → `this._requestIdToRequestPausedEvent.set(requestId, ...)`; symmetrically
   `_onRequestWillBeSent` buffers a willBeSent whose pause has not arrived).
   Either order pairs. **But** the pairing only happens when both events have
   arrived, and the engine cannot emit `willBeSent` while it is blocked inside
   the hook waiting for the decision — so the plan's ordering requirement
   stands with a sharper mechanism: **the engine must record + fire
   `requestWillBeSent` live BEFORE calling the hook**, or the pause is never
   paired and the navigate deadlocks. (The plan's "must emit before" was
   right; its implied reason — that the driver drops a misordered pause — was
   wrong. The driver buffers; the deadlock is the engine's, not the driver's.)
4. **`data:` URLs are never paused — by the driver, too.** `_onRequestPaused`
   returns without continuing for `data:` URLs, and `_onRequestWillBeSent`
   skips them when interception is enabled. Veyra mirrors this: the loader
   never consults the hook for `data:` URLs (phase-1 ineligible), and the
   server never forwards a pause for one.

### §1.2 — Plan correction: Gate 1 step 8 (storageState restore) cannot be end-to-end in M50

The plan's Gate 1 step 8 reads "browser.newContext({ storageState }) restore
end-to-end". That is **unachievable in M50**, proven from the driver source
(the M49 eval §5.1b claim, re-verified here). The restore script
(`coreBundle.js` offset ~2587845, `restore(originState)`) runs, in order:

1. `navigator.serviceWorker.getRegistrations()` — safe in Veyra
   (`navigator.serviceWorker` is undefined → `[]`).
2. **IndexedDB prologue** — `this._global.indexedDB.databases()` — throws
   `TypeError` when `indexedDB` is undefined (Veyra has no such global), caught
   by the surrounding try/catch and rethrown as
   `"Unable to restore IndexedDB: …"`. **This throws before the
   `localStorage.setItem` lines run.**
3. `sessionStorage.clear()` / `localStorage.clear()` / `setItem` loop — the
   part M50 was meant to unblock.
4. `_restoreOPFS` — safe when the state carries no OPFS data
   (`navigator.storage.getDirectory()` throws, caught, `originState?.opfs`
   is undefined → early return).

So the restore has **two independent blockers**: interception (M50) and the
`indexedDB` prologue (M51). M50's Gate 1 step 8 therefore asserts the
**interception half only**: after M50, `browser.newContext({ storageState })`
must fail with the IndexedDB error — not with the M49 error
(`Protocol error (Network.setCacheDisabled): Method not found`) — proving
the interception half is unblocked. Full end-to-end restore becomes M51
Gate 1's headline. Building a stub `indexedDB.databases()` returning `[]`
inside M50 to force step 8 green was rejected: it would expose a
nonfunctional Web API as implemented (M7 honesty rule), and it is M51's
scope. **This correction is for the parent to judge; it is not a failure of
the mechanism.**

### §1.3 — Where pattern matching lives (plan §1 open question, settled)

The plan left open "how `Fetch.enable`'s actor command keeps the per-target
intercepted set accurate across session close/disconnect". The answer, after
reading the actor loop: **there is no actor command for interception at
all.** The engine thread is blocked inside the hook during a pause, so any
actor command that needs a reply (`SetInterception`, `Fetch.disable`
resolution) would queue behind the blocked navigate and deadlock. Instead:

- A shared `Arc<Mutex<HashSet<u64>>>` (target ids with Fetch enabled) is
  created in `EngineActor::start`, cloned into the engine thread and into the
  `EngineActor` handle. The server writes it **synchronously** on
  `Fetch.enable` / `Fetch.disable` (no await, no engine-thread round-trip).
  The engine thread reads it in `navigate_on_tab` (before installing the
  hook) — the hook is installed only for targets in the set.
- Pattern matching itself lives in the **server** (`Session.fetch_patterns`,
  per session — its natural home). The hook **always pauses** when installed:
  it builds a `TargetEvent::FetchPaused` carrying a fresh `mpsc::Sender` and
  blocks on the paired receiver. The server's `event_texts` for that event
  checks the owning session's patterns: match → forward
  `Fetch.requestPaused` to the client + store the sender in the connection's
  pending table; no match → send `InterceptDecision::Continue` through the
  sender immediately (no client involvement, no storing). Sessions without
  Fetch enabled ignore the event entirely.
- Fail-open is structural, not a timeout: dropping the sender (connection
  close, session destroy) closes the channel, and the hook treats a closed
  channel as `Continue`. `Fetch.disable` additionally resolves every pending
  entry for its target to `Continue` explicitly before clearing the patterns.

### §1.4 — The hook, the ids, and the split chain

- **Hook types live in `veyra-resource`** (`crates/veyra-resource/src/intercept.rs`,
  re-exported by `veyra-engine-api`): `InterceptQuery { url, method,
  headers, resource_type, network_request_id }`, `InterceptDecision`
  (`Continue { url?, method?, headers?, post_data? }` /
  `Fulfill { status, headers, body }` / `Fail { error_reason }`),
  `InterceptionHook = Box<dyn FnMut(InterceptQuery) -> InterceptDecision + Send>`,
  plus `url_pattern_matches` (Chrome Fetch urlPattern: `*` = any sequence,
  `?` = one character; consecutive `*` collapse). The engine-api cannot own
  them: the loader consults the hook, and engine-api depends on
  veyra-resource, not the reverse.
- **Ids are minted by the engine, once, before the fetch.**
  `fetch_many_logged` mints `next_request_id()` ("req-N", the existing
  counter) for every request that lacks one, **only when the interception
  hook is installed**, and stores it on `ResourceRequest.request_id` (new
  field). The loader attaches it to the outcome (`LoadedResource.request_id`
  / `ResourceError.request_id`, new fields); the record functions use the
  attached id when present and mint fresh exactly as today when absent.
  When interception is off, no id is minted early and the observable id
  sequence is unchanged.
- **The chain is split around the hook.** `NetworkLog` gains
  `record_request_started` (a lone `requestWillBeSent`) and the `emit_chain`
  body is factored into started + rest (unsplit callers observe byte-identical
  output). The engine records + fires the started event **live** (via the
  navigation hook — the document reuses the existing `DocumentNetwork`
  milestone, fired twice; subresources use a new
  `NavigationMilestone::NetworkEvents`) before consulting the hook, and
  records the rest after the fetch. Non-live paths (no navigation hook)
  stash the document's started+rest events and splice them at position 0
  after `load_html`, mirroring `record_document_ok`'s prepend — `load_html`
  clears the log, so recording before it without stashing would lose the
  document block.
- **Choke points, exactly as planned:** `navigate_network` (document fetch)
  and the loader's `fetch_many` phase 2 (subresources). The JS `fetch()` hook
  is untouched (out of scope). `start_preload` returns early when the
  interception hook is installed (a preloaded cache entry would let the
  loader skip the pause).
- **The loader consults the hook in phase 2** (after eligibility: `data:`
  inline, scheme check, cap — so the hook never sees a request the loader
  would not fetch). Per `to_fetch` entry, in input order: Continue → the
  entry joins the batch (possibly with a replaced URL / headers);
  Fulfill → a synthetic `HttpResponse` is placed in that slot (no client
  call); Fail → `Err(NetError::Aborted)` (reason `"Aborted"`) or
  `Err(NetError::Io(...))` (any other reason) in that slot. The batch fetch
  runs once over the Continued entries; results are reassembled in input
  order. A Fulfill still flows through the loader's `finish()` MIME/caps
  checks — fulfilled bytes are data, not a bypass.
- **Continue overrides, honestly bounded:** a `url` override re-targets the
  fetch (the resource keeps its original identity); `headers` are applied as
  the client's extra headers (same-name defaults are replaced — `HeaderMap`
  insert semantics — and the client's `cookie` header is still applied after
  them, so a route handler cannot override `Cookie`: documented deviation).
  A `method` override other than `GET`, or a `postData`, is an honest error
  (the engine only ever sends GET): `NetError::Io("method override not
  supported")` / `NavigationError::Network` for the document. Redirects
  after a continue are NOT re-paused (documented deviation, as planned).
- **Document fulfill / fail:** a Fulfill returns the body as the document
  without touching the network, then flows through the same content-type
  gate as a real fetch (a fulfilled non-HTML document is refused honestly).
  A Fail records `record_document_failed` and returns
  `NavigationError::Network`.

### §1.5 — Cache control (real, per-tab)

- `Network.setCacheDisabled` is **real**: the engine holds
  `cache_disabled_tabs: HashSet<u64>` (target ids); `navigate_network` uses
  `fetch_no_cache` (or the new `fetch_raw_with_headers_no_cache`) when the
  active tab is in the set, and `fetch_many_logged` passes
  `cache_disabled` into the loader so the batch uses `use_cache: false`
  (skips cache read AND write — `fetch_async`'s `use_cache` gates both).
  Set via a normal `EngineCommand` (`SetCacheDisabled`) — the flows that send
  it (session init, `clearCache`) never run inside a navigate, so the actor
  queue is safe here. Documented limitation: a `setCacheDisabled` sent
  *during* a navigate queues until the navigate completes (Chrome applies it
  immediately); unobservable in the Playwright flows.
- `Network.clearBrowserCache` clears the tab's **context** HTTP cache (new
  trait method `clear_cache_for_context`, default no-op; `HyperClient`
  clears that context's `MemoryCache`) via `EngineCommand::ClearBrowserCache`.
  Scope note: Chrome clears the whole browser cache; Veyra clears the tab's
  context partition (the unit Playwright addresses per session).
- `FetchRequest` gains `headers: Vec<(String, String)>` (default empty) and
  `use_cache: bool` (default true); `HyperClient::fetch_many` passes both
  into `fetch_async`, and dedup keys on the full request (different headers
  or cache mode = different fetch). The trait default honours them via the
  existing single-fetch methods (documented wart: the default has no
  no-cache+headers combination, so it applies the headers with the cache on;
  only test doubles take that path — the real client supports all four
  combinations).

### §1.6 — The await pump (plan §1 open question, settled)

`run_connection` splits the socket into `sink` + `stream`, and until now
`await_with_live_events` could only forward broadcast events while a
navigate awaited — an incoming `Fetch.continueRequest` sat unread in the
socket while the engine blocked in the hook: deadlock. The fix threads the
stream through: `run_connection` → `handle_message` → `dispatch` →
`await_with_live_events` (new `stream` parameter). The wait's `select!`
gains a third arm on `stream.next()`:

- `Fetch.continueRequest` / `Fetch.fulfillRequest` / `Fetch.failRequest` /
  `Fetch.disable` are dispatched **inline** by a narrow handler (same
  session resolution as `handle_message`, same `dispatch_fetch` helper the
  normal path uses) and their response is sent on the sink immediately.
  Resolving a pause must NOT end the navigate await — it only unblocks the
  engine thread; the `fut` arm still decides when the wait ends.
- Any other message arriving mid-wait is **buffered** on the `Connection`
  and replayed by `handle_message` after the wait returns, in arrival order
  (its own responses are sent after the navigate response). Nothing is
  dropped silently. Playwright sends only Fetch actions mid-navigate; the
  buffer exists for raw CDP clients.
- `Fetch.enable` is deliberately NOT dispatched inline (it would only affect
  the *next* navigation; replay-after-navigate is correct for it).

### §1.7 — Out of scope (as planned, unchanged)

`browserContext.route()` (`Browser.setRequestInterception` /
`Browser.setCacheDisabled` fan-out); JS `fetch()` interception; response-stage
pausing (honest `-32602`); `Fetch.getResponseBody` (0 driver hits;
`Network.getResponseBody` already exists); auth challenges
(`Fetch.authRequired` / `Fetch.continueWithAuth` — the engine never raises
one); `Network.setRequestInterception` + `Page.setCacheDisabled` (not in the
Chromium driver path); any change to cascade, layout, cookies, storage, or
the drivers; BiDi needs nothing (BiDi has no Fetch domain; a BiDi-driven
navigation on a Fetch-enabled target still pauses and resolves via the CDP
session — cross-protocol edge case, no BiDi code changes).

## §2 — Phase A: measurements (baseline, before the fix)

M50 is a feature, not an optimization: there is no perf baseline to beat.
The before-state is the M49-verified blocker state, re-confirmed here by
the regression runs (not by a fresh measurement — nothing was re-measured
that M49 already proved):

- **No Fetch domain at all.** The CDP Network domain had only
  enable/disable/setBypassServiceWorker/getResponseBody. `Fetch.enable`
  returned `-32601 Method not found`, and so did
  `Network.setCacheDisabled` — the first method in Playwright's restore
  path (M49 eval §5.1b, re-verified from `coreBundle.js` in §1.2 above).
- **`browser.newContext({ storageState })` restore failed with the
  interception error.** M49 Gate 1 (`playwright-storage.mjs`) recorded
  `restoreBlocker: "browser.newContext: Error setting storage state:"`
  and `restoredViaPlaywright: false`. The regression run in §4 re-runs
  that same script against the M50 binary and still records
  `restoredViaPlaywright: false` — but the blocker is now the IndexedDB
  prologue (§4, Gate 1 step 8), which is the point: the interception half
  moved, the IndexedDB half did not.
- **Battery baselines (post-M49, the numbers Gate 3 must reproduce plus
  exactly the new tests):** default **923**, real-text **943**,
  no-default **923**, stub **15**, paint **36**, bidi **36**, devtools
  **106**. M11 hashes as listed in the plan. Fuzz 2000/2000, 0 panics.

## §3 — Implementation

### §3.1 — Files changed

| File | Change |
|---|---|
| `crates/veyra-net/src/client.rs` | `NetError::Aborted` (+ Display `"request aborted"`, `net::ERR_ABORTED` in `net_error_text`); `FetchRequest { headers, use_cache }` + `new()` defaults; trait default `fetch_many` honours both; new trait methods `fetch_raw_with_headers_no_cache` (default drops headers) + `clear_cache_for_context` (default no-op); `HyperClient::fetch_many` passes headers/use_cache into `fetch_async`; `HyperClient` implements both new methods; `HttpResponse::synthetic(url, status, headers, body)` (no hops, `from_cache: false`). |
| `crates/veyra-resource/src/intercept.rs` | **NEW.** `InterceptQuery`, `InterceptDecision`, `InterceptionHook`, `url_pattern_matches` (`*` any sequence, `?` one char, consecutive `*` collapse; empty pattern matches only the empty URL) + 5 unit tests. |
| `crates/veyra-resource/src/loader.rs` | `request_id: Option<String>` on `ResourceRequest` / `LoadedResource` / `ResourceError` (+ all literal constructions patched, incl. `scan.rs`, engine-api, `resource_fuzz.rs`); `net_reason` Aborted arm; `fetch_many` delegates to new `fetch_many_with_hook(reqs, hook, cache_disabled)` — phase-2 hook consultation, synthetic fulfill/fail slots, batch reassembly in input order, id attach to outcomes; fallback id mint prefix `int-N` (never `req-N`, avoids collision with the engine counter). Tests: `CannedClient` records headers seen (`fetch_raw_with_headers` / `_no_cache` overrides) + `loader_with_headers` helper + new `fetch_many_with_hook_applies_continue_fulfill_fail` test. |
| `crates/veyra-resource/src/lib.rs` | Export of the intercept types. |
| `crates/veyra-engine-api/src/lib.rs` | Re-exports intercept types + `url_pattern_matches`; `NetworkLog`: `emit_chain` refactored into `emit_started` + `emit_rest` (exactly equivalent output), `emit_failed` into `emit_started` + `emit_failed_rest`; new `record_request_started`, `record_document_response` (rest only), `record_document_failed_rest`; `record_loaded` / `record_failed_resource` reuse a pre-minted id (Some = started already emitted, emit rest only; None = old path); `record_response_chain` gained a `started: bool` param (`record_fetch` passes false). Engine fields `interception_hook` + `cache_disabled_tabs: HashSet<u64>`; setters `set_interception_hook`, `interception_enabled()`, `set_cache_disabled_for_tab`, `active_tab_cache_disabled()`, `clear_cache_for_tab` (finds the tab's context id → `http_client.clear_cache_for_context`); `navigate_network` split (pre-fetch started event only when intercepted AND live; hook consultation: Continue → `fetch_raw_with_headers` / `_no_cache` when cache-disabled, Fulfill → `HttpResponse::synthetic`, Fail → Aborted/Io; the method/postData refusal is `Err(NetError::Io(...))` flowing into the normal error path, NOT an early return — an early return would skip failure recording); `fetch_many_logged` split (mint ids, pre-record started, fire `NetworkEvents` milestone live when a navigation hook is installed, clone reqs with ids, pass hook to loader); `start_preload` early return when a hook is installed + `FetchRequest::new` fix; `drop_tab_js` removes the tab from `cache_disabled_tabs`. New `NavigationMilestone::NetworkEvents` variant. |
| `crates/veyra-devtools/src/actor.rs` | `TargetEvent::FetchPaused { target_id, interception_id, url, method, headers, resource_type, network_request_id, decision_tx: mpsc::Sender<InterceptDecision> }`; `EngineActor.interception_enabled: Arc<Mutex<HashMap<u64, usize>>>` + sync `set_interception_enabled(target_id, enabled)` (refcount; poison recovers via `into_inner`) + `is_interception_enabled`; `EngineCommand::SetCacheDisabled` / `ClearBrowserCache` + actor methods + engine-thread arms; `engine_thread_main` takes the shared set; `navigate_on_tab` takes it, installs the interception hook when armed (static `NEXT_INTERCEPT`, ids `intercept-N`, blocks on `decision_rx.recv()` defaulting to `InterceptDecision::cont()` on a closed channel), clears both hooks after `navigate_with_loader`; milestone match gained a `NetworkEvents` arm. |
| `crates/veyra-devtools/src/server.rs` | Imports `mpsc`, `SplitStream`, `decode_base64`, `url_pattern_matches`, `InterceptDecision`; `Session` gains `fetch_enabled`, `fetch_patterns: Vec<String>`, `pending_interceptions: HashMap<String, mpsc::Sender<InterceptDecision>>` + `fetch_matches()` + `resolve_pending_to_continue()`; `Connection` gains `buffered: Vec<String>`; `detach_session` resolves pending + drops the refcount; `resolve_all_pending()` for disconnect; `take_pending()` (-32602 unknown); sync `dispatch_fetch_action()` (continue/fulfill/fail/disable); free `parse_fetch_headers()` (array of {name,value} or object); dispatch arms: `Fetch.enable` (patterns validated, Response stage → -32602, refcount only on the 0→1 transition, `handleAuthRequests` ignored), `Fetch.continue/fulfill/fail/disable` via `dispatch_fetch_action`, `Network.setCacheDisabled` (real, via actor), `Network.clearBrowserCache`; `event_texts` `FetchPaused` arm (per-session pattern check, stores a `decision_tx` clone in the pending table, `Fetch.requestPaused` with requestId/request/frameId/resourceType/networkId); `event_texts` `Destroyed` arm fail-open (resolve pending + drop refcount, incl. the default session); `await_with_live_events` gains a `stream` param + third select arm (Fetch answers inline via `handle_buffered_message`, others buffered, Ping/Pong/Close handling); `handle_message` gains a `stream` param + buffered drain; `dispatch` gains a `stream` param, both navigate/reload arms pass it; `run_connection` passes `&mut stream` + `resolve_all_pending()` after the loop. |
| `crates/veyra-bidi/src/dispatch.rs` | `TargetEvent::FetchPaused { .. } => Vec::new()` no-op arm (BiDi has no Fetch domain; M50 out of scope for BiDi). |
| `crates/veyra-devtools/tests/client/playwright-intercept.mjs` | **NEW** Gate 1 (8 steps, §4). Accepts a `VEYRA_BIN` env override (default `target/debug/veyra`, matching the frozen-script convention); run with `VEYRA_BIN=$PWD/target/release/veyra`. |
| `crates/veyra-devtools/tests/client/cdp-intercept.mjs` | **NEW** Gate 2 (steps a–j, §4). Same `VEYRA_BIN` override. |
| `crates/veyra-engine-api/tests/intercept.rs` | **NEW** Gate 0 integration tests (4 tests, §4). |
| `docs/INTERCEPTION_EVALUATION.md` | **NEW** (this file, §§1–6). |

Whole workspace builds clean, **0 warnings / 0 errors** (debug + release).
No temp instrumentation was added at any point
(`grep -rn "m50-" crates/` = 0 before and after the gates).

### §3.2 — Two build fixes (mechanical, not design)

- `SplitStream` takes **1** generic arg, not 2 (as the first draft assumed).
- `decode_base64` returns `Option`, not `Result` — use `ok_or`, not
  `map_err`. Both were caught by the compiler on the first build.

### §3.3 — Pre-existing wart, left alone

The `HashMap` unused-import warning in
`crates/veyra-net/src/client.rs:13` appears only when the crate is built
without the `network` feature (as a dependency of veyra-resource); it is
feature-dependent and pre-dates M50. Not introduced by M50, not touched.

## §4 — Gates

All gates run sequentially on an idle VM, release binary rebuilt from the
final source (`cargo build --release --offline`), except the frozen
regression scripts which run as-is against the freshly rebuilt debug binary
(their hardcoded `target/debug/veyra`).

### Gate 0 — Rust unit + integration tests: GREEN (12 new tests)

- `url_pattern_matches`: 5 tests (`*` / `?` / exact / no-match / `**`
  collapse) — `veyra-resource`.
- `fetch_many_with_hook_applies_continue_fulfill_fail`: 1 test —
  Continue re-heads the real fetch (override header observed at the
  client), Fulfill serves hooked bytes without a client call, Fail
  aborts with `NetError::Aborted` attached, Fulfill with the wrong MIME
  is rejected by `finish()` (`BadContentType`), a `data:` URL is never
  consulted, pre-minted ids ride through to the outcomes.
  `veyra-resource` lib total: **42 passed** (was 41).
- `cache_disabled_flag_round_trips_and_dies_with_tab` +
  `start_preload_returns_early_when_interception_armed`: 2 tests —
  `veyra-engine-api` lib total: **7 passed** (was 5).
- `tests/intercept.rs`: 4 tests — hook fulfills the document (title
  `Fulfilled`, server body unused), Continue rewrites the document URL
  (`/ok` → `/final`, title `Redirect target`), Fail aborts the document
  navigation (`"network error: request aborted"`), hook fulfills a
  subresource script (`/app.js` hooked body runs, `#t` =
  `'fulfilled'`).

### Gate 1 — Playwright (`playwright-intercept.mjs`, NEW): GREEN (8 steps, 21 assertions)

1. Route continue with a modified header — the server sees
   `x-intercepted: yes`; the default user-agent is still sent.
2. Fulfill custom status/headers/body — the fulfilled body runs, the
   server is **never hit** for that URL (hit counter 0), response status
   is the fulfilled 201.
3. Abort (`'aborted'`) — exactly one `requestfailed` with `ERR_ABORTED`,
   server never hit, page keeps loading.
4. Non-matching URL loads normally; the route handler never fires.
5. `data:` URL never pauses (handler sees no `data:` URL, still fires
   for `/plain.js`); the image element survives with its `data:` src
   intact (see §5.1 for why the render check is weaker than planned).
6. `unrouteAll` — handler silent, page loads.
7. Route on the DOCUMENT request — fulfilled `<html>` renders, server
   never hit.
8. **Headline (per the §1.2 correction):** `browser.newContext({
   storageState })` now fails with
   `Unable to restore IndexedDB: cannot convert 'null' or 'undefined' to
   object` — and NOT with the M49 `setCacheDisabled` error. The
   interception half is unblocked; full restore is M51's headline.

### Gate 2 — raw CDP (`cdp-intercept.mjs`, NEW): GREEN (steps a–j, 14 named assertions)

- (a) `Fetch.enable` catch-all + `handleAuthRequests` → `{}`.
- (b) Raw pause shape + ordering: `Network.requestWillBeSent` arrives
  BEFORE `Fetch.requestPaused` for the same `networkId`, for the
  document (loaderId) and for a script (`req-N`).
- (c) `Fetch.continueRequest` (plain) lets the document load — asserted
  by the navigate completing (an unanswered pause would hang the
  navigate and trip the 15 s timeout race, which fails with the recent
  event log).
- (d) `Fetch.fulfillRequest` serves a script the server never sees.
- (e) `Fetch.failRequest` `"Aborted"` → `Network.loadingFailed`
  `net::ERR_ABORTED`, page keeps loading.
- (f) `Network.setCacheDisabled` true/false + `Network.clearBrowserCache`
  → `{}`.
- (g) Unknown requestId `intercept-99999` → **-32602**.
- (h) `Fetch.disable` → no more pauses.
- (i) Response-stage pattern → **-32602** (honest error).
- (j) Pattern filtering `*/only-this*` → exactly one pause (only-this.js
  fulfilled, other.js loads normally, server hit once for other.js).

### Gate 3 — battery + regressions + fuzz: GREEN

- **Battery (final source):** default **935/0**, real-text **955/0**,
  no-default **935/0** — exactly the post-M49 baselines (923/943/923)
  plus the 12 new M50 tests, zero flakes (the known
  `m12_probe_layouts_stay_out_of_phases` /
  `measurer_counters_add_up` race did NOT appear in any run). Stub
  **15/0**, paint **36/0**, bidi **36/0**, devtools **106/0**.
  One transient failure occurred during the implementation session on a
  first engine-api lib run (4 passed, 1 failed in one binary, never
  reproduced), then 3 full runs green + the new tests isolated 3/3 green
  — treated as the known flake class, not a regression.
- **M11 hashes:** style `0x6a9085a8656cf962` + geometry hashes unchanged
  (both unit tests green by name).
- **Fuzz** `./target/release/veyra fuzz --iterations 2000 --seed 42`:
  **2000/2000, 0 panics, slowest 6709 µs (#0).**
- **Regressions (all run, each by name):** Gate 1 **12/12** (click,
  contexts, dom-mo, early-dcl, innertext, keyboard, multitab, network,
  screenshot-mo, stable, storage, touch — the required 10 are the 9 old
  + `playwright-storage`; the extra 2 are run and green too). Gate 2
  **22/22** (contexts, dom, early-dcl, get-properties-enumerable,
  innertext, input-keyboard, input-mouse, layout-metrics,
  matches-closest, multitab, network, node-dispatch, node-global,
  node-isconnected, objectid-fresh, preload, raf-rect, return-by-value,
  screenshot-clip, storage, timer-tick, touch — the required 20 are the
  19 old + `cdp-storage`; the extra 2 are run and green too). The
  plan/eval docs never enumerate the regression lists by name, only by
  count, so the full candidate set was run instead of guessing a subset.
  BiDi `puppeteer-contexts-bidi` `{"ok":true}`. Early-DCL: CDP dclAtMs
  **42** vs navAtMs 3,022 (slowCss 3000) / Playwright dclMs 3,028 <
  loadMs 3,141. Preload css/js/png **38/38/38 ms** vs DCL 507 ms.
  `playwright-multitab` n1:8/n2:14 (M49: 9/15) — `window.__n` is a
  wall-clock timer counter, not a deterministic count; the delta is +6
  in both, the script's own assertion (`n2 > n1`) passes. Not a
  regression.
- **No stray servers** after the gates (`ps aux | grep "[v]eyra"` empty).
  No temp instrumentation (`grep -rn "m50-" crates/` = 0).

## §5 — Deviations and findings

### §5.1 — Gate 1 step 5: the render check had to be weakened (test bug, not engine bug)

The plan's step 5 says "a `data:` URL never pauses (the page loads it
fine with interception on)". The first draft asserted the render via
`img.complete && img.naturalWidth === 1` — it returned `undefined`:
**Veyra binds no `HTMLImageElement.complete` / `naturalWidth` at all.**
The replacement check used `img.src` — that threw
`TypeError: cannot convert 'null' or 'undefined' to object`: **Veyra
binds no `HTMLImageElement.src` either** (the engine reads `src` via
`get_attribute("src")` internally; it is not exposed as a JS property).
The final check uses the bound `getAttribute('src')` and asserts the
element + `data:` src survive the load intact. The decode itself is
proven at the loader level (`fetch_many` data: tests assert the PNG
decodes inline). Missing `complete` / `naturalWidth` / `.src` bindings
are pre-existing gaps, not M50's — recorded here as named follow-ups,
not built into M50.

### §5.2 — Gate 1 step 8 is the §1.2 correction, not the plan as written

Full `storageState` restore end-to-end is **not** green in M50 (see
§1.2): the restore now fails on the IndexedDB prologue, one step past
the M49 interception error. This is the plan's own correction, verified
from the driver source before building — not a surprise found at the
gate. M51's headline is the full restore.

### §5.3 — Deviations from Chrome, as designed (all in §1)

- Redirects after a continue are **not** re-paused.
- A route handler **cannot** override the `Cookie` header (the client's
  cookie header is applied after the override headers).
- `Network.clearBrowserCache` clears the tab's **context** partition,
  not the whole browser cache.
- `setCacheDisabled` sent *during* a navigate queues until the navigate
  completes (Chrome applies it immediately); unobservable in the
  Playwright flows.
- Response-stage patterns are an honest **-32602** (the sync engine
  cannot pause a response).
- `Fetch.getResponseBody` is not built (0 driver hits); `Network.
  getResponseBody` already exists.
- BiDi has no Fetch domain; a BiDi-driven navigation on a
  Fetch-enabled target still pauses and resolves via the CDP session
  (cross-protocol edge case, no BiDi code changes).

### §5.4 — The `m12` / `measurer` flake class, again

One transient engine-api lib failure during the implementation session
(4 passed, 1 failed in one binary, never reproduced) — same shape as
the known probe-counter race. Isolated 3/3 + full re-runs green. Not a
regression, not chased further.

### §5.5 — Runtime restart during Gate 3 (process note)

The no-default battery's first run was cut mid-way by a runtime restart
(log truncated at 52/82 result lines, mid `test262_modules.rs`); the
run was repeated from scratch and completed **935/0** (82 lines). The
real-text run's recovery notice arrived after its result was already
confirmed (`955/0`). Nothing was inferred from a partial run.

## §6 — Verdict

**M50 is DONE and verified.** `Fetch` interception works end-to-end
through the real Playwright driver (`page.route()` continue / fulfill /
abort, document + subresource, `data:` never paused, disable flows) and
through raw CDP (pause shape + `requestWillBeSent`-before-pause ordering,
continue / fulfill / fail, -32602 for unknown ids and Response-stage
patterns). `Network.setCacheDisabled` is real per-tab state and
`Network.clearBrowserCache` clears the context cache. The battery
reproduces the post-M49 baselines plus exactly the 12 new M50 tests
(935/955/935), M11 hashes are unchanged, fuzz is 2000/2000 with 0
panics, and every regression candidate (12 Playwright + 22 CDP + BiDi)
is green.

The one headline that is **not** green is the one the plan corrected
before building: full `storageState` restore end-to-end. M50 unblocked
exactly its half — the restore now fails on the IndexedDB prologue
instead of on `Network.setCacheDisabled`. That is M51's headline, and
the chain continues there without a new tap.

## §7 — Parent verification (independent, 2026-11-10 ~05:30–06:00 WIB)

Logs: `~/workspace/m50-logs/v50-*.txt` (battery, hashes, fuzz;
the two new gates were run live from the terminal, their
`{"ok":true}` outputs are quoted below, not saved to files).

- **Temp instrumentation:** `grep -rn "m50-" crates/` = 0 (checked
  before the gates; the builder reports the same after them).
- **Builds:** debug + release exit 0, 0 warnings (rebuilt by me
  from the final source before any gate ran).
- **Battery (mine, sequential, idle VM): default 935/0,
  real-text 955/0, no-default 935/0, stub 15/0, paint 36/0,
  bidi 36/0, devtools 106/0** — exact match with the builder
  on every suite (923/943/923 + exactly the 12 new M50 tests).
  Zero flakes in my runs (the builder's one transient
  engine-api failure and the mid-battery runtime restart are
  both recorded in §5.4–§5.5 and neither reproduced for me).
- **M11 hashes:** `m11_style_hashes_unchanged` ok,
  `m11_geometry_hashes_unchanged` ok (lib tests).
- **Fuzz (mine, release): 2000/2000, 0 panics, slowest
  6,242 µs (#0)** — #0 is first-iteration warmup; the count
  matches (the builder's slowest was 6,709 µs #0, same class).
- **Gate 1 (mine, release): `playwright-intercept.mjs` →
  `{"ok":true}`** (8 steps; the tail lines I saw confirm
  step 8: "restore fails with the IndexedDB error OK" +
  "no setCacheDisabled error OK"). **Gate 2 (mine, release):
  `cdp-intercept.mjs` → `{"ok":true}`** (steps a–j; tail
  lines confirm step j: "only the matching URL pauses OK"
  + "filtered fulfill + normal load OK").
- **Restore repro (mine, the M49 repro script run from a
  temp copy in the client dir, deleted after):** the error
  is now **`Unable to restore IndexedDB: cannot convert
  'null' or 'undefined' to object`** — the `setCacheDisabled`
  blocker is gone, IndexedDB is the next blocker. This is
  the same error the builder's Gate 1 step 8 asserts.
- **Regressions (mine, final binary): Gate 1 12/12**
  (click "5", contexts ok, dom-mo, early-dcl
  dclMs 3012 < loadMs 3039, innertext 131, keyboard
  "!Efan", multitab n1:8/n2:14 delta +6, network ok,
  screenshot-mo 13,754 bytes, stable rect 200×100,
  storage origins 2, touch 5/4/3) — **Gate 2 22/22**
  (contexts, dom 230×130, early-dcl CDP dclAtMs 43 vs
  navAtMs 3017, get-properties-enumerable, innertext
  131, input-keyboard, input-mouse, layout-metrics
  800×600, matches-closest, multitab, network,
  node-dispatch, node-global, node-isconnected,
  objectid-fresh, preload css/js/png 43/44/44 ms vs
  DCL 459 ms, raf-rect, return-by-value,
  screenshot-clip 100×100, storage, timer-tick,
  touch) — **BiDi `{"ok":true}`** — **early-DCL
  Playwright dclMs 3014 < loadMs 3039**. No stray
  servers (one `ps` hit was my own shell — the known
  trap; re-check 0).
- **Process note (my own mistake, recorded here):** my
  first two gate invocations failed with `ENOENT`
  because I passed a wrong relative `VEYRA_BIN` path
  (three `..` instead of four from the client dir) —
  and the first Gate 2 batch ran the frozen scripts
  against the **debug** binary (they hardcode it via
  `new URL('../../../../target/debug/veyra')` and
  ignore `VEYRA_BIN`; only the M44+ scripts honor the
  override). Both are my invocation errors, not
  engine behavior: I re-ran `cdp-early-dcl` with the
  correct release path (green, dclAtMs 43 vs
  navAtMs 3017) and the debug binary I had just built
  from the same final source, so the debug-batch
  results stand as regression evidence on the final
  source.
- **Code reads (mine):** the hook installation in
  `navigate_on_tab` (actor.rs:1935 — sends
  `TargetEvent::FetchPaused`, blocks on
  `decision_rx.recv()`, defaults to Continue on a
  closed channel — the fail-open); the loader's
  `fetch_many_with_hook` (loader.rs:498 — phase-1
  pre-checks, `data:` never reaches the hook, phase-2
  consultation, batch reassembly in input order);
  `Fetch.enable` (server.rs:3860 — Response stage →
  -32602, `handleAuthRequests` accepted+ignored,
  refcount on the 0→1 transition); the `FetchPaused`
  event arm (server.rs:4550 — per-session pattern
  check, pending table under the interception id;
  a pause with zero matching sessions resolves by
  channel-drop → Continue, which is how the filtered
  non-matching URLs load without a pause).
- **Placement note:** the intercept types live in
  `veyra-resource/src/intercept.rs`, not in
  engine-api as the plan suggested — a reasonable
  placement (the loader is the choke point) and the
  eval §3.1 documents it. No objection.
- **Caveats:** (1) The builder's per-structure
  measurements in §2 are builder-measured; I
  reproduced the consequences (gates + battery +
  restore error), not the tables. (2) Gate 1 step 5's
  weakened render check stands as written in §5.1 —
  the missing `HTMLImageElement.complete` /
  `naturalWidth` / `.src` bindings are real,
  pre-existing, and now named follow-ups (they are
  also a natural part of the M54 HTML* work). (3) The
  "route handler cannot override the `Cookie` header"
  deviation (§5.3) is builder-stated; I did not
  independently re-prove it — it is a small, plausible
  consequence of the client applying its cookie header
  after overrides, and it does not affect the gates.

**DONE decision: M50 DONE.** The interception mechanism
is complete and proven through the real Playwright and
raw-CDP paths that exist; the one plan headline not met
as written (full `storageState` restore) was corrected
in §1.2 before building and is blocked by exactly one
named gap — IndexedDB — which is M51, next in the chain.
Battery baselines post-M50: default **935**, real-text
**955**, no-default **935**, stub **15**, paint **36**,
bidi **36**, devtools **106**.
