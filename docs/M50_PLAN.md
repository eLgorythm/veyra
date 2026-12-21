# M50 — Request interception (Fetch domain)

**Status: DONE — parent verified 2026-11-10 ~06:00 WIB.
Eval `docs/INTERCEPTION_EVALUATION.md` §7. Authorized by El's tap "Request
interception dulu" (2026-11-10 03:33:45 WIB) + "Lanjutkan
semua gap nya" (03:34:10 WIB) — the chain covers all
named gaps in order: M50 interception, M51 IndexedDB,
M52 navigation history, M53 BiDi locateNodes, M54 global
Element/HTML* + document.createRange, M55 intrinsic
form-control size.**

The M49 blocker, unblocked: `browser.newContext({
storageState })` restore fails on `Network.setCacheDisabled`
-32601 today. This milestone builds the interception the
restore path needs — and, as the same mechanism,
`page.route()` continue / fulfill / abort through the
real Playwright path.

## §0. Audit (parent, verified from source)

### Driver contract (playwright-core 1.65.0,
`crNetworkManager.ts` — the Chromium/CDP path)

- Enable: `_updateProtocolRequestInterceptionForSession`
  sends **`Network.setCacheDisabled { cacheDisabled }` +
  `Fetch.enable { handleAuthRequests: true, patterns:
  [{ urlPattern, requestStage: "Request" }] }`**,
  awaited via `Promise.all`. Disable: `Fetch.disable`
  (+ `setCacheDisabled { false }`).
- `clearCache()` (called by `setStorageState` for mode ≠
  `"initial"`, i.e. exactly the restore path): sends
  `Network.setCacheDisabled { true }` then `{ false }`
  per session + **`Network.clearBrowserCache`**.
- Pause: **`Fetch.requestPaused`** carries `requestId`
  (the Fetch interception id — what `continueRequest` /
  `fulfillRequest` / `failRequest` address), `request
  { url, method, headers, postData }`, `frameId`,
  `resourceType`, and **`networkId`** (the Network
  requestId — Playwright correlates the pause with the
  earlier `Network.requestWillBeSent` through it).
  **Veyra must emit `requestWillBeSent` BEFORE
  `requestPaused` for the same request, with the same
  id.** `data:` URLs are NEVER paused (Playwright
  returns from `_onRequestPaused` without continuing —
  a paused `data:` URL hangs forever). A pause with no
  `networkId` is auto-continued by Playwright.
- Actions: `continue()` → `Fetch.continueRequest
  { requestId, url?, method?, postData?, headers? }`;
  `fulfill({ status, headers, body })` →
  `Fetch.fulfillRequest { requestId, responseCode,
  responsePhrase, responseHeaders, body (base64) }`;
  `abort(errorCode)` → `Fetch.failRequest { requestId,
  errorReason }` (the driver asserts the reason before
  sending, so the server only ever receives a valid
  one).
- `Fetch.getResponseBody`: **0 hits** — Playwright
  never calls it for routes. `Fetch.continueWithAuth`:
  only for auth challenges; Veyra never emits
  `authRequired`, so it is not needed.
- **NOT in the Chromium path** (different NetworkManager,
  not `CRNetworkManager`): `Network.setRequestInterception`
  + `Page.setCacheDisabled`. Do NOT build them.
- `Browser.setRequestInterception` +
  `Browser.setCacheDisabled`: context-level only
  (`browserContext.route()`). Out of M50 scope
  (page-level only) — named follow-up, not built here.

### Server state

The CDP Network domain has `enable` / `disable` /
`setBypassServiceWorker` / `getResponseBody` only
(server.rs:3437–3467). There is NO Fetch domain, NO
`Network.setCacheDisabled`, NO `Network.clearBrowserCache`.
`ServerState::frame_id(target_id)` (server.rs:123) is
the frameId the pause event must carry.

### Engine choke points (where a request can be paused)

- Document: `navigate_network` (engine-api lib.rs:2446)
  calls `http_client.fetch_raw(&ctx, &display)`
  directly; the loaderId is the document's network
  requestId (M39 contract).
- Subresources: `fetch_many_logged` (lib.rs:2657) →
  loader `fetch_many` → `client.fetch_many`; each fetch
  has its own network requestId + kind (→ resourceType).
- JS `fetch()`: the fetch hook (lib.rs:1061) is a THIRD
  choke point. **Out of M50 scope** (named follow-up):
  document + subresources only.
- Preload thread (M46): the forked client fetches
  during parse with no engine-thread hook context, and
  a preloaded cache entry would let the loader skip the
  pause entirely. **Rule: when interception is enabled
  for a tab, `start_preload` returns early (no preload
  for that navigation)** — simple, honest, documented.
  The loader then pauses every fetch normally.

### The hard part (the design must solve this)

The engine is synchronous; the decision comes from the
CDP client over the wire. The existing pattern to
mirror is `NavigationHook` (engine-api lib.rs:245 —
fire-and-forget), but interception needs a **blocking
question**: the engine thread blocks until the actor
answers. The actor's await loop (`await_with_live_events`,
M44) already pumps WS messages while a command is in
flight — M50 extends that pump to also dispatch
`Fetch.continueRequest` / `fulfillRequest` /
`failRequest` to a pending-interception table while a
navigate is awaiting. The hook is installed on the
engine once (when the first session enables Fetch) and
the actor's implementation decides per tab: Fetch
enabled for that tab → pause on that tab's session;
otherwise → Continue immediately (no event, no wait).

## §1. Design

### Engine (`crates/veyra-engine-api/src/lib.rs`, new
module `intercept.rs` suggested)

```rust
pub struct InterceptQuery {
    pub tab_id: u64,
    pub url: String,
    pub method: String,              // "GET" (loader) — the only method the engine sends today
    pub headers: Vec<(String, String)>,
    pub post_data: Option<Vec<u8>>,  // None today (GET only); carried for the contract
    pub network_request_id: String,  // == the NetworkLog requestId for this fetch
    pub resource_type: String,       // "Document" | "Stylesheet" | "Script" | "Image" | "Other"
}
pub enum InterceptDecision {
    Continue { url: Option<String>, method: Option<String>, headers: Option<Vec<(String, String)>>, post_data: Option<Vec<u8>> },
    Fulfill { status: u16, headers: Vec<(String, String)>, body: Vec<u8> },
    Fail { error_reason: String },   // the Fetch errorReason string, e.g. "Aborted"
}
pub type InterceptionHook = Box<dyn FnMut(InterceptQuery) -> InterceptDecision + Send>;
```

- `Engine::set_interception_hook(Option<InterceptionHook>)`
  (same shape as `set_navigation_hook`).
- The hook wraps BOTH choke points: `navigate_network`
  (before `fetch_raw`; `Fulfill` returns the fulfilled
  body as the document WITHOUT hitting the network —
  the rest of navigation proceeds from it exactly as
  from a fetched response; `Fail` records
  `record_document_failed` with the mapped error and
  returns `NavigationError::Network(...)`) and
  `fetch_many_logged` (per fetch, before the client
  call; `Fulfill` synthesizes the `HttpResponse` the
  loader expects; `Fail` produces the loader error for
  that URL; `Continue` with modifications applies them
  to the outgoing request).
- A `Fulfill` for a subresource must still flow through
  the loader's MIME/caps checks (the fulfilled body is
  data, not a bypass of the loader's gates).
- Redirects: the client follows them internally (max 5);
  a continued request's redirects are NOT re-paused
  (documented deviation — Chrome re-pauses each hop;
  Veyra's fetch is one `block_on`).
- The hook is consulted for every fetch of a tab while
  ANY session has Fetch enabled; the actor answers
  Continue immediately for tabs without it.

### Server (`crates/veyra-devtools/src/server.rs`, new
Fetch domain)

- `Fetch.enable { patterns?, handleAuthRequests? }`:
  store per-session `{ patterns: Vec<FetchPattern>,
  enabled: true }`. Patterns use Chrome's Fetch
  urlPattern syntax (`*` = any sequence, `?` = one
  char) — implement a small matcher in the server with
  unit tests (no new deps). No patterns (or empty) →
  pause everything (Chrome behavior). **`requestStage`
  other than `"Request"` → -32602** ("response stage
  not supported" — the sync engine cannot pause a
  response; honest error, not a silent accept;
  Playwright only ever sends `"Request"`).
  `handleAuthRequests` is accepted and ignored
  (documented: the engine never raises auth challenges,
  so `authRequired` is never emitted).
- `Fetch.disable`: clear the session's patterns; any
  pending pause for that session resolves Continue.
- `Fetch.continueRequest { requestId, url?, method?,
  postData?, headers? }` / `Fetch.fulfillRequest
  { requestId, responseCode, responsePhrase,
  responseHeaders, body (base64) }` / `Fetch.failRequest
  { requestId, errorReason }`: resolve the pending
  interception with the matching decision. Unknown
  requestId → -32602. Malformed (bad base64, missing
  responseCode) → -32602. `continueRequest` with
  `postData` (base64) is accepted and carried.
- `Fetch.requestPaused` event (emitted by the actor's
  hook implementation): `{ requestId:
  "intercept-N" (fresh, monotonic per server),
  request: { url, method, headers: [{name, value}],
  hasPostData, postData? }, frameId:
  ServerState::frame_id(target_id), resourceType,
  networkId: <the query's network_request_id> }`.
  **Never pause a `data:` URL** (auto-Continue in the
  actor, no event). The pause is emitted on the tab's
  session only.
- Pending-interception table (server-side): requestId
  → `std::sync::mpsc::Sender<InterceptDecision>` (the
  engine thread blocks on the matching Receiver inside
  the hook). The navigate await loop
  (`await_with_live_events`) is extended to dispatch
  incoming `Fetch.*` methods to this table while
  awaiting — a `Fetch.continueRequest` arriving for a
  pending id resolves it WITHOUT ending the navigate
  await (the navigate reply still comes from the
  engine). Session close / disconnect / `Fetch.disable`
  resolves all its pending interceptions to Continue
  (fail-open — the engine must never hang on a dead
  client).
- `Network.setCacheDisabled { cacheDisabled }`: REAL —
  a per-tab flag in the engine; while set for a tab,
  that tab's fetches bypass the HTTP cache (no read,
  no write). `Network.clearBrowserCache`: clears the
  tab's context HTTP cache (the per-context caches
  from M42; the server knows the session's tab →
  context).
- No new threads (the engine thread blocks inside the
  hook; the actor pumps). No `unsafe`, no new deps.

### Files

- NEW `crates/veyra-engine-api/src/intercept.rs`
  (+ wiring in `lib.rs`: hook field, setter, both
  choke points, the per-tab cache-disabled flag,
  `start_preload` early-return when interception is
  enabled for the tab).
- `crates/veyra-devtools/src/server.rs`: the Fetch
  domain, the pending table, the extended await pump,
  `Network.setCacheDisabled` + `Network.clearBrowserCache`.
- NEW gate scripts (see §2). NO changes to veyra-style,
  veyra-layout, veyra-dom, veyra-net (except a cache
  bypass flag IF the client needs one — the builder
  proves whether it can live in engine-api alone),
  veyra-js, or the drivers. BiDi needs nothing (the
  BiDi surface has no interception API).

## §2. Gates

Post-M49 baselines: default **923**, real-text **943**,
no-default **923**, stub **15**, paint **36**, bidi
**36**, devtools **106**. M11 hashes unchanged. Fuzz
2000/2000.

- **Gate 0 — Rust:** urlPattern matcher unit tests
  (`*`/`?`, exact, no-match, `**`); decision
  application (fulfill synthesizes the response the
  loader expects; fail maps to the loader error);
  cache-disabled flag (bypass read + write);
  `start_preload` early-return when interception is
  enabled; hook unit test (Continue/Fulfill/Fail round
  trip through a test hook).
- **Gate 1 — Playwright (NEW `crates/veyra-devtools/
  tests/client/playwright-intercept.mjs`):** local
  fixture server. Steps (all exact): (1) `page.route`
  continue with a modified request header (the server
  sees the modified header); (2) fulfill with a custom
  status + headers + body (the server is NEVER hit for
  that URL — hit counter proves it; the page shows the
  fulfilled body); (3) abort (the request fails with
  `requestfailed`, page keeps loading); (4) a
  non-matching URL loads normally (server hit counter
  proves no pause was needed — the route handler never
  fires for it); (5) a `data:` URL never pauses (the
  page loads it fine with interception on); (6)
  interception disabled → requests flow with no pause
  (route removed, server hits normal); (7) route on the
  DOCUMENT request (fulfill `<html>...</html>` — the
  storageState restore shape); (8) **THE HEADLINE:
  `browser.newContext({ storageState })` restore
  end-to-end** — a context with localStorage items,
  `storageState()` collected, a fresh context created
  with it, the page shows the restored items (this was
  the M49 blocker; it must be green now). Exit 0 iff
  all pass.
- **Gate 2 — raw CDP (NEW `crates/veyra-devtools/tests/
  client/cdp-intercept.mjs`):** `Fetch.enable` /
  `disable`, `Network.setCacheDisabled` true/false,
  `Network.clearBrowserCache`, the raw `requestPaused`
  shape (requestId + networkId + frameId +
  resourceType present; `requestWillBeSent` arrived
  first for the same networkId), continue / fulfill /
  fail via raw CDP, unknown requestId → -32602,
  Response-stage pattern → -32602.
- **Gate 3 — battery + regressions + fuzz:** full
  battery (deltas only for the new tests), M11 style +
  geometry hashes, `./target/release/veyra fuzz
  --iterations 2000 --seed 42` → 2000/2000, 0 panics;
  regressions **10/10 Gate 1** (9 old +
  `playwright-storage`) + **20/20 Gate 2** (19 old +
  `cdp-storage`) + BiDi + early-DCL (CDP + Playwright)
  + preload. Temp instrumentation (if any) uses the
  `[m50-…]` prefix and is removed + `grep -rn "m50-"
  crates/` = 0 before and after the gates.

## §3. Delivery

- Eval doc: append M50 §§1–6 to a new `docs/
  INTERCEPTION_EVALUATION.md` (same shape as the
  per-milestone evals); parent writes §7 after
  independent verification.
- Flip this plan to DONE after the parent's DONE decision.
- `ENGINE_DECISIONS.md` §58, `ARCHITECTURE.md` §3.53,
  `ROADMAP.md` M50 entry, `COMPATIBILITY.md` (Wikipedia
  row + Playwright row: storageState restore green;
  Network/Fetch rows), MEMORY.md + GOAL.md, goal entry.
- Report to El in Indonesian, measured numbers only,
  then continue the chain (M51 IndexedDB) without
  waiting for a new tap — the chain authorization
  covers it.

## §4. Out of scope (do NOT fold in)

- `browserContext.route()` (`Browser.setRequestInterception`
  + `Browser.setCacheDisabled` fan-out) — named
  follow-up, separate milestone.
- JS `fetch()` interception (the third choke point).
- Response-stage pausing (honest -32602, see §1).
- `Fetch.getResponseBody` (the driver never calls it —
  0 hits; `Network.getResponseBody` already exists).
- Auth challenges (`Fetch.authRequired` /
  `Fetch.continueWithAuth` — the engine never raises
  one).
- `Network.setRequestInterception` + `Page.setCacheDisabled`
  (not in the Chromium driver path — do not build
  dead methods).
- Any change to the cascade, layout, cookies, storage,
  or the drivers.
