# M155 Plan — BiDi `userContext` in every payload that carries a `context`

El picked A (2026-11-30 21:58 WIB): the deferred userContext bundle
from the daily research 2026-11-30. The choice opens again only
after M155 is DONE and verified.

## §0. Scope

Every BiDi payload that carries a `context` field also carries
`userContext` with the owning user-context id (`"default"` for the
default context), per W3C BiDi — the live CDDL still marks it
optional (`?`), but every spec algorithm always sets it, and WPT
PR 61830 (spec PR #1144) now asserts it unconditionally.

Surfaces in scope:

- `browsingContext.create` result.
- `navigationStarted`, `navigationCommitted`, `domContentLoaded`,
  `load`, `historyUpdated`.
- Network: `beforeRequestSent`, `responseStarted`,
  `responseCompleted`, `fetchError` (plus the blocked variants).
- `script` RealmInfo (`WindowRealmInfo` +
  `DedicatedWorkerRealmInfo`) in `getRealms` / `realmCreated`
  (including sandbox realms and the `ContextsRecreated` backfill).

Already correct — do not touch: `BrowsingContextInfo`
(`getTree` / `contextCreated`) and
`browser.getUserContexts` / `createUserContext`.

Out of scope: `userPromptOpened` / `userPromptClosed` (Veyra has
no dialogs — moot, as with `handleUserPrompt`), download events
(none exist), `realmDestroyed` (spec shape is `realm` only),
anything CDP-side (no `userContext` concept there), any
Puppeteer/Playwright client change, and any engine behavior
change — navigation, network, and realm lifecycles are untouched;
this is payload shape only.

## §1. Audit pins (parent, 2026-11-30, verified from code)

- `crates/veyra-bidi/src/dispatch.rs`: only TWO payload sites
  carry `userContext` today — `context_info` (:857,
  `info.browser_context_id.as_deref().unwrap_or("default")`)
  and `getUserContexts` / `createUserContext` (:1529-1574).
  Everything else: zero hits in event payloads.
- Create result (~:1935):
  `Ok(json!({ "context": info.target_id }))` — no
  `userContext`; both the `user_context` param and
  `info.browser_context_id` are in scope there.
- Nav converter arms (:3888-4010): all five events build
  `json!({context, navigation, timestamp, url})` with
  `context_id(*target_id)` only.
- `ContextsRecreated` (:4020) + sandbox loop (:4045): RealmInfo
  is built INLINE (not via `realm_info_for`), with no
  `TargetInfo` in scope — only `target_id` + `url`.
- Network: blocked `responseStarted` arm (:3711-3735) inside
  the converter; `bidi_before_request_sent` (:4276);
  `network_bidi_events` (:4379, sync) with the
  `responseStarted` / `responseCompleted` / `fetchError` arms
  (:4511-4640). All take `target_id` only.
- `realm_info_for` (:873) + `realm_info_for_worker` (:899): no
  `userContext`. Callers that DO have a `TargetInfo` in scope:
  `learn_sandbox_event` (:808), the worker backfill (:318-331),
  `getRealms`, the `WorkerCreated` arm.
- `TargetEvent` enum (`crates/veyra-devtools/src/actor.rs:42`):
  `WorkerCreated` ALREADY carries `browser_context_id: String`
  — the in-repo precedent for threading the id through the
  event. The nav variants (`NavigationStarted`,
  `NavigationCommitted`, `DomContentLoaded`, `LoadFired`,
  `NavigatedWithinDocument`, `ContextsRecreated`),
  `NetworkEvents`, `ResponsePaused` (:186), `AuthPaused`
  (:218) carry `target_id` only.
- Emission helpers take `target_id` only:
  `broadcast_navigation_started` (actor.rs:3452, free fn),
  `broadcast_network_events` (actor.rs:3330, free fn). Their
  call sites must supply the context id.
- **HARD CONSTRAINT: `target_event_to_bidi_events` is SYNC**
  (`pub fn`, dispatch.rs:3449) with ~20 call sites including
  the live server loop (server.rs:777, :833, :967). Making it
  async is RULED OUT — never await an actor round-trip inside
  event conversion (M141 starvation lesson). The context id
  MUST travel inside the `TargetEvent` data. `network_bidi_events`
  is sync for the same reason.
- 28 test constructions of the affected variants in the
  dispatch.rs test module will need the new field (counted by
  grep) — the builder updates them; a test that constructs a
  nav variant without the field does not compile.

## §2. Spec (live W3C BiDi — the builder MUST re-read the live text, not trust this plan's quotes)

- `BaseNavigationInfo`: CDDL still `? userContext`, but "get
  the navigation info" steps 5–6 always set it. Same for
  `CreateResult` step 13 and the `HistoryUpdatedParameters`
  trigger.
- `network.BaseParameters`: `userContext` mandatory but
  NULLABLE — null iff `context` is null. Veyra network events
  always have a context, so Veyra's value is always a string;
  pin that (never null in Veyra).
- `script.WindowRealmInfo` + `DedicatedWorkerRealmInfo`: verify
  from live text whether the WORKER shape carries
  `userContext`. If yes, add it to `realm_info_for_worker`;
  if no, document why not with the citation — do not guess.
- WPT PR 61830 (spec PR #1144): asserts `userContext`
  unconditionally in `assert_base_parameters` et al.; test
  `user_context_tentative.py` renamed `user_context.py`.
- Value rule (same as `context_info`):
  `browser_context_id.unwrap_or("default")`. A named
  context's id is the exact string the client passed to
  `createUserContext`.

## §3. Implementation shape (pinned)

1. `actor.rs`: add `browser_context_id: String` to
   `NavigationStarted`, `NavigationCommitted`,
   `DomContentLoaded`, `LoadFired`, `NavigatedWithinDocument`,
   `ContextsRecreated`, `NetworkEvents`, `ResponsePaused`,
   `AuthPaused`. Follow the `WorkerCreated` precedent
   (`String`, not `Option`; `"default"` when the target has
   none).
2. Thread it from the call sites:
   `broadcast_navigation_started` + `broadcast_network_events`
   gain the parameter; `NavigatedWithinDocument`'s five sites
   (actor.rs:2490, :2557, :2991, :3062, :3148),
   `ResponsePaused` / `AuthPaused` construction (:3631,
   :3660), `NetworkEvents` construction (:3340, :3734, :3737)
   — each site passes the emitting target's context id
   (verify per site what info is in scope; the engine actor
   knows the tab).
3. `dispatch.rs` converter: each nav arm adds
   `"userContext": <variant field>`; the `NetworkEvents` arm
   passes it into `network_bidi_events` (new parameter),
   which adds it to all four events plus the blocked
   `responseStarted` arm; the `ResponsePaused` / `AuthPaused`
   arms likewise.
4. `realm_info_for` + `realm_info_for_worker`: add
   `"userContext": info.browser_context_id.as_deref().unwrap_or("default")`
   (the `context_info` one-liner, verbatim).
5. `ContextsRecreated` arm: add `userContext` to BOTH inline
   RealmInfo shapes (default pair + sandbox loop) from the
   variant's field. A tiny shared helper is preferred over a
   third copy of the shape if it stays readable; do NOT
   refactor `realm_info_for` to take parts unless it removes
   duplication.
6. `browsing_context_create` result:
   `{"context": ..., "userContext": ...}` from the created
   target's own id (same `unwrap_or("default")` rule).
7. Tests: update the 28 test constructions; add unit tests for
   the `realm_info_for` / `realm_info_for_worker` shapes, and
   a converter-level test that a nav event for a named-context
   target carries that id (not `"default"`).

## §4. Gate (new script, BiDi-only — CDP has no equivalent)

New `crates/veyra-bidi/tests/client/puppeteer-user-context.mjs`
(joins the regression globs → regressions 182 → 183).
Loopback fixture only (`http://127.0.0.1:0`), spawn the debug
binary, one JSON summary line, exit 0 iff all checks pass.

Every check asserts the EXACT string, never mere presence — a
hardcoded `"default"` must fail the named-context checks:

1. Create result: default tab → `"default"`;
   `createUserContext` `"wc1"` + tab in it → `"wc1"`.
2. Nav events: `goto` in the default tab → all of
   `navigationStarted` / `navigationCommitted` /
   `domContentLoaded` / `load` carry `"default"`; same in the
   `wc1` tab → `"wc1"`.
3. `historyUpdated`: `pushState` in the `wc1` tab → `"wc1"`,
   `navigation` null.
4. Network: `fetch` to the loopback fixture in the `wc1` tab →
   `beforeRequestSent` / `responseStarted` /
   `responseCompleted` carry `"wc1"`; a failing fetch (closed
   port) → `fetchError` carries `"wc1"`.
5. Realms: `getRealms` in the `wc1` tab → `WindowRealmInfo`
   `"wc1"`; `realmCreated` on navigation → `"wc1"`; a
   sandboxed realm (`addPreloadScript` or `createRealm`) →
   `"wc1"`; a dedicated-worker realm in the `wc1` tab → `"wc1"`
   IF the §2 verdict says the worker shape carries it.
6. Discrimination: a default tab AND a `wc1` tab alive at
   once; events from each carry their OWN id (the
   anti-hardcode check).

Negctl vs the preserved M154 parent binary (debug
`ab5075e8…`, release `0e53c345…`): expect **0/N** — every
check asserts a field the old binary never sends. If any
check passes on the old binary, the check is vacuous —
rewrite it.

## §5. Out of scope / deviations

- No behavior change: navigation, network, realm lifecycle,
  subscriptions, intercept arming — all untouched. Payload
  shape only.
- No CDP change. No client-library change.
- `userPromptOpened` / `userPromptClosed`: no dialogs exist
  in Veyra (moot). Download events: none exist.
  `realmDestroyed`: spec shape is `realm`-only.
- If the live spec text shows `DedicatedWorkerRealmInfo`
  does NOT carry `userContext`, the worker check is dropped
  from the gate with the citation in the eval — not faked.

## §6. Verification expectations (parent's drivers)

- Baselines = M154 parent-verified: battery
  1767/1787-eff/1767/66, TND 103/47, fuzz 2000/2000, M11 ✓✓,
  cross-check 5490; regressions 182/182 → 183 (new script);
  raw 16/16; Gate 3 23/23; probes 11/11 both + old 3/3;
  jscompat 80/0/0 both + 6/6; CDP 91/16, BiDi 39 arms
  (BiDi arm count UNCHANGED — no new commands, payload
  fields only).
- `veyra-js` untouched → `--lib` stays 248/248.
  `veyra-bidi --lib` moves only by the new unit tests the
  builder adds (record the exact delta; battery totals move
  by the same count in default/realtext/nodefault).
- Builder runs: builds + gates + negctl + lib unit tests
  only (same scope as M154). Parent runs battery /
  regressions / raw / Gate 3 / probes / jscompat with its
  own drivers.
- Binaries preserved in `~/workspace/m155-logs/` (debug +
  release); the parent preserves its own copies in
  `m155-logs-v/`.
