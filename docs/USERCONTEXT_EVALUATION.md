# M155 — BiDi `userContext` in every payload carrying a `context`: evaluation

## §0. Summary (builder)

M155 threads the owning user-context id through every BiDi payload that
carries a `context`, as the W3C BiDi spec requires (and as WPT PR 61830
now enforces). Before this milestone Veyra sent `userContext` only in
`BrowsingContextInfo` (`getTree` / `contextCreated`) and in
`browser.getUserContexts` / `createUserContext`; every navigation,
network, and realm payload omitted it. After it, `browsingContext.create`
results, `navigationStarted` / `navigationCommitted` / `domContentLoaded` /
`load` / `historyUpdated`, all four network events
(`beforeRequestSent` / `responseStarted` / `responseCompleted` /
`fetchError`, including the blocked variants), and `WindowRealmInfo`
(`getRealms` / `realmCreated`, default and sandbox) carry the exact
owning id — `"default"` for the default context, the minted `ctx-N`
for a named one.

Shape of the change: `browser_context_id: String` added to ten
`TargetEvent` variants (the `WorkerCreated` precedent), resolved at
the actor and threaded through the sync converter — `target_event_to_bidi_events`
stays sync, per the M141 rule. No engine behavior changed; this is
payload shape only. CDP is untouched.

Gate: new `crates/veyra-bidi/tests/client/puppeteer-user-context.mjs`,
**12/12** on the M155 binary, **0/12** on the preserved M154 parent
binary (negctl). Unit tests: `veyra-bidi --lib` 81 → **87** (+6 new),
`veyra-devtools --lib` 8/8 unchanged.

Three plan corrections (§4): `FetchPaused` was missing from the
plan's variant list although its blocked event is in scope; the plan's
§3.4 instruction to add `userContext` to `realm_info_for_worker` is
wrong per live spec text (`DedicatedWorkerRealmInfo` carries no
`userContext` — the worker gate check is dropped, not faked); and
the plan's `createUserContext "wc1"` phrasing is imprecise —
Veyra mints the id (`ctx-N`), so the gate reads the minted id and
asserts that exact string.

## §1. What changed (code)

Two source files, one gate script, six new unit tests. No CDP-side
change, no client change, no engine behavior change.

### `crates/veyra-devtools/src/actor.rs` — the id travels in the event

- Ten `TargetEvent` variants gain `browser_context_id: String`
  (`LoadFired`, `NavigationStarted`, `NavigationCommitted`,
  `DomContentLoaded`, `NavigatedWithinDocument`, `ContextsRecreated`,
  `NetworkEvents`, `FetchPaused`, `ResponsePaused`, `AuthPaused`).
  `String`, not `Option`, following the `WorkerCreated` precedent:
  a target always has a context, and `"default"` is the value when
  it has no named one.
- New helper `browser_context_id_for(engine, target_id)` (after
  `target_info_for`): resolves via `target_info_for(...).and_then(|i|
  i.browser_context_id).unwrap_or("default")`.
- `broadcast_network_events` resolves the id internally (engine in
  scope at all 8 call sites). `broadcast_navigation_started` /
  `broadcast_navigation_committed` gain a `browser_context_id: &str`
  parameter, resolved at their 5 call sites each (Evaluate,
  CallFunctionOn, DispatchMouseEvent, DispatchTouchEvent,
  DispatchKeyEvent — the committed call sits right after the started
  call in each arm). `broadcast_navigation_burst` resolves once
  internally and stamps all three sends (`DomContentLoaded`,
  `ContextsRecreated`, `LoadFired`).
- All five `NavigatedWithinDocument` construction sites carry the
  field (Evaluate, CallFunctionOn, mouse, touch, key).
- The `move` closures capture the id at install time, never by
  resolving inside the closure: `navigate_on_tab_with`'s
  navigation-hook closure (Started / Committed / DomContentLoaded /
  DocumentNetwork / NetworkEvents, plus the post-navigation
  `ContextsRecreated` / `LoadFired` sends), `install_network_live_hook`
  (Started / Committed / DocumentNetwork / NetworkEvents), and
  `install_interception_hook` (FetchPaused / ResponsePaused /
  AuthPaused). The tab exists at install time in every case
  (`switch_to_tab` succeeded, or the hook is installed on a live
  target), so the capture cannot go stale.
- `FetchPaused` is in the list although plan §3.1 omitted it (§4.1).

### `crates/veyra-devtools/src/server.rs` — CDP needs no `userContext`

Six match arms gain `..` for the new field and otherwise ignore it
(`ContextsRecreated`, `DomContentLoaded`, `NavigatedWithinDocument`,
`FetchPaused`, `AuthPaused`, `NetworkEvents`). The other four arms
already had `..`. No CDP payload changes.

### `crates/veyra-bidi/src/dispatch.rs` — the converter stamps it

- `realm_info_for` gains the one-liner from `context_info`:
  `"userContext": info.browser_context_id.as_deref().unwrap_or("default")`.
  `realm_info` delegates to it, so `getRealms` and
  `learn_sandbox_event` get it free.
- `realm_info_for_worker` is deliberately UNCHANGED (§2, §4.2).
- `browsing_context_create` result becomes
  `{"context": ..., "userContext": ...}` (from
  `info.browser_context_id`, `"default"` when absent).
- Converter arms destructure `browser_context_id` and stamp
  `"userContext"` into: `FetchPaused` (defensive build via
  `bidi_before_request_sent`, which gains a `user_context: &str`
  parameter), `ResponsePaused` / `AuthPaused` (blocked-event JSON),
  all five nav arms, both inline `RealmInfo` shapes in
  `ContextsRecreated` (default pair + sandbox loop).
- `network_bidi_events` gains a `user_context: &str` parameter
  (threaded from the `NetworkEvents` arm) and stamps all four
  event JSONs (`beforeRequestSent` via the two
  `bidi_before_request_sent` call sites, `responseStarted`,
  `responseCompleted`, `fetchError`).
- The 28 test constructions of the affected variants gain
  `browser_context_id: "default".to_string()`.

### New unit tests (`dispatch.rs`, `mod tests`) — 6, all passing

- `browsing_context_create_result_carries_default_user_context` —
  live `dispatch` round-trip, result `userContext == "default"`.
- `realm_info_for_window_carries_user_context` — named `"wc1"` on
  the window and sandbox shapes, `"default"` on the default shape.
- `realm_info_for_worker_carries_no_user_context` — pins the §2
  verdict: no `userContext` key on the worker shape.
- `navigation_started_converter_carries_named_user_context` —
  converter-level, `browser_context_id "wc1"` →
  `navigationStarted` params `userContext == "wc1"`.
- `network_events_converter_carries_named_user_context` —
  `synthetic_chain()` through the converter with `"wc1"`; every
  emitted event carries it.
- `contexts_recreated_converter_carries_named_user_context` —
  default + sandbox `realmCreated` carry `"wc1"`;
  `realmDestroyed` carries no `userContext` (it carries no
  context at all, per spec).

### Gate script

- `crates/veyra-bidi/tests/client/puppeteer-user-context.mjs`
  (new, BiDi-only; see §3). Joins the regression globs:
  regressions 182 → 183.

## §2. Spec (live W3C BiDi text)

Re-read from the live text at https://w3c.github.io/webdriver-bidi/
(page crawled 2026-11-30 15:00 UTC; spec last commit 2026-11-26),
not from the plan's quotes. All plan §2 quotes verified EXCEPT the
worker shape.

- `browsingContext.BaseNavigationInfo`: CDDL still
  `? userContext`; "get the navigation info" steps 5–6 always set
  it. Confirmed.
- `browsingContext.CreateResult`: `? userContext`; step 13 always
  sets it. Confirmed.
- `browsingContext.HistoryUpdatedParameters`: `? userContext`;
  trigger steps 2–4 always set it. Confirmed.
- `network.BaseParameters`: `? userContext: browser.UserContext /
  null` — null iff `context` is null; "process a network event"
  step 11 sets it. Veyra network events always have a context,
  so Veyra's value is always a string — pinned (never null here).
  Confirmed.
- `script.WindowRealmInfo`: `? userContext`, and "get the realm
  info" sets it for both Window and SandboxWindowProxy globals.
  Confirmed.
- **`script.DedicatedWorkerRealmInfo`: NO `userContext`.** The CDDL
  (spec lines 12152–12160) has only `realm` / `origin` / `type` /
  `owners`, and the "get the realm info" algorithm for
  `DedicatedWorkerGlobalScope` (lines 12292–12296) sets only
  `realm` / `origin` / `owners`. The plan §2 claim that the worker
  shape carries it does not trace to the live text. Verdict: the
  worker check in gate item 5 is DROPPED with this citation, and
  `realm_info_for_worker` stays unchanged — adding the field
  would be a spec violation, not a compat win (see §4.2).

## §3. Gates

### New gate: `puppeteer-user-context.mjs` — 12/12

Driven over the raw WebSocket, not Puppeteer: Puppeteer 25.19.0
cannot surface `userContext` from any event, so asserting the exact
wire values needs the wire. The transport is the repo's proven
raw-WS gate pattern (`raw-bidi-test.mjs`: Node's built-in global
WebSocket, no client library); the filename keeps the
`puppeteer-*` convention of this dir so the regression globs pick
it up (§4.4).

The named context id is minted by the server (`browser.createUserContext`
→ `ctx-1`); the gate reads it and asserts that exact string
everywhere — never a literal (§4.3). Fixture is a loopback HTTP
server in the script; the failing fetch uses a port bound then
closed. One JSON summary line on stdout, per-check lines on stderr.

| # | Check | Result (new binary) |
|---|-------|---------------------|
| 1 | `create-default` — create result `userContext == "default"` | PASS (`"default"`, context 2) |
| 2 | `create-named` — minted id + tab in it → result `==` minted id | PASS (minted `"ctx-1"`, result `"ctx-1"`, context 3) |
| 3 | `nav-default` — started/dcl/load in default tab carry `"default"` | PASS |
| 4 | `nav-named` — started/dcl/load in named tab carry `"ctx-1"` | PASS |
| 5 | `history-named` — `historyUpdated` in named tab: `"ctx-1"`, `navigation` null | PASS |
| 6 | `net-ok-named` — before/responseStarted/responseCompleted for `fetch('/data')` in named tab carry `"ctx-1"` | PASS |
| 7 | `net-fail-named` — `fetchError` for refused fetch in named tab carries `"ctx-1"` | PASS |
| 8 | `realms-named` — `getRealms` (named tab, incl. sandbox `sb1`) all window realms carry `"ctx-1"` | PASS |
| 9 | `realms-default` — `getRealms` (default tab) window realm carries `"default"` | PASS |
| 10 | `realm-created-named` — `realmCreated` on navigation in named tab carries `"ctx-1"` | PASS (2 events) |
| 11 | `realm-created-sandbox` — `realmCreated` for sandbox `sb1` carries `"ctx-1"` | PASS (`realm-3-1`) |
| 12 | `discrimination` — whole log scanned (29 events): no event from one tab carries the other's id, and the field is present on events from both tabs | PASS |

Log: `~/workspace/m155-logs/gate-new2.log` (+ `.err`).

### Negctl: 0/12 on the preserved M154 parent binary

Binary verified by sha before the swap (debug `ab5075e8…`,
`~/workspace/m154-logs-v/veyra-m154-debug`); `pgrep -x veyra`
clean before each swap; M155 binary restored after with `cmp` +
sha (`b842c94c…`). Every check fails on the old binary with the
field `undefined`/`null` — the checks are non-vacuous.

One subtlety, owned on the record: the first negctl run scored
1/12, not 0/12 — check 12 passed because it counted *any* event
carrying `userContext`, and `browsingContext.contextCreated`
already carried it before M155 (pre-existing correct surface).
The check was strengthened to exclude `contextCreated` from its
presence half, re-run 12/12 on the new binary, and re-run 0/12 on
the old binary. Log: `~/workspace/m155-logs/gate-negctl.log`
(+ `.err`).

### Gate-script fixes during the run (script bugs, not engine bugs)

- `script.evaluate` does not await promises by default, so the
  fetch expressions now return a plain `'sent'` string instead of
  the fetch promise; the network events are the assertion.
- `location.pathname` does not reflect `history.pushState` in this
  engine (pre-existing behavior, outside M155 scope — see §5);
  check 5 asserts only that the script ran plus the event shape.
- `sb.result?.realm` was `sb.realm` (`ok()` already unwraps the
  result).

## §4. Plan corrections and deviations

1. **`FetchPaused` was missing from plan §3.1's variant list,
   but its blocked event is in scope.** Plan §0 says network
   events "plus the blocked variants"; the blocked
   `beforeRequestSent` is built from `TargetEvent::FetchPaused`
   (defensive build via `bidi_before_request_sent` when no held
   event exists). The defensive build has no id source except the
   variant field, so `browser_context_id: String` was added to
   `FetchPaused` too, and `bidi_before_request_sent` takes the id
   as a parameter. The interception-hook closure captures it at
   install time, same as `ResponsePaused` / `AuthPaused`.
2. **Plan §3.4 is wrong for the worker shape.** It says add
   `userContext` to "`realm_info_for` + `realm_info_for_worker`".
   Live spec text (§2) proves `DedicatedWorkerRealmInfo` carries
   no `userContext`, so `realm_info_for_worker` stays unchanged,
   the `WorkerCreated` converter arm needs no change, and the
   worker check is dropped from the gate — with the citation,
   not faked.
3. **Plan §1's `NetworkEvents` construction list is incomplete.**
   Besides actor.rs:3340 (`broadcast_network_events`), :3734 and
   :3737 (milestone conversions in `install_network_live_hook`),
   there are two more in the `navigate_on_tab_with`
   navigation-hook closure (:3819 `DocumentNetwork`, :3826
   `NetworkEvents`). All five construction sites carry the field.
4. **Gate transport: raw WebSocket, not Puppeteer** (§3). The plan
   pins the filename and the checks, not the transport; Puppeteer
   cannot surface the field under test. The raw-WS pattern is the
   repo's proven gate pattern.
5. **Gate item 1 phrasing: `createUserContext "wc1"`.** Veyra's
   `browser.createUserContext` (M42, spec-conformant) takes no
   client-chosen id — it mints `ctx-N`. The gate reads the minted
   id and asserts that exact string everywhere; the literal
   `"wc1"` survives only in the converter-level unit tests, where
   it is a synthetic id. The discrimination property is unchanged
   (a hardcoded `"default"` fails every named check).

## §5. Deviations, open notes, and behavior notes

- `location.pathname` does not update after `history.pushState`
  (gate run: evaluate returned `'pushed:/'` after pushing
  `'/pushed'`). The `historyUpdated` event itself fires with the
  correct shape. This is engine behavior outside M155's
  payload-shape scope; noted here, not fixed, not gated.
- `userPromptOpened` / `userPromptClosed`: out of scope, moot —
  Veyra has no dialogs. Download events: none exist.
  `realmDestroyed`: spec shape is `realm` only, untouched.
  CDP: untouched (six server.rs arms gain `..` only).
- No new BiDi commands, no CDP method/domain change, no engine
  behavior change. `veyra-js` untouched.

## §6. Verification tallies (builder's own runs)

- Lib unit tests: `veyra-bidi --lib` **87 passed** (baseline 81,
  +6 new M155 tests, 0 failed); `veyra-devtools --lib` **8 passed**
  (baseline 8, unchanged). Logs: `~/workspace/m155-logs/unit-bidi.log`,
  `~/workspace/m155-logs/unit-devtools.log`.
- Builds: `cargo build --offline` debug + release, both exit 0.
  Logs: `~/workspace/m155-logs/build-debug.log`,
  `~/workspace/m155-logs/build-release.log`.
- Binaries preserved in `~/workspace/m155-logs/`:
  - debug `veyra-m155-debug` —
    `b842c94c0ae97a393c9c6d7c3c1e7ebbe20d55b3299b313137dfac7c3dcb678c`
  - release `veyra-m155-release` —
    `dda30a38eb4a98bfd00edbf8fe7fd49d447a12f5c97db0936cecd341e713773d`
- Gate: **12/12** new binary, **0/12** M154 parent binary (negctl).
- Scope per the brief: builds + gates + negctl + lib unit tests
  ONLY. Battery / regressions / raw / Gate 3 / probes / jscompat
  are the parent's (baselines carried from M154 parent-verified:
  battery 1767/1787-eff/1767/66, TND 103/47, fuzz 2000/2000,
  regressions 182/182, raw 16/16, Gate 3 23/23, probes 11/11 both
  + old 3/3, jscompat 80/0/0 both + 6/6, CDP 91/16, BiDi 39 arms,
  `veyra-js --lib` 248/248 — unchanged by this milestone except
  the `veyra-bidi --lib` +6 and regressions 182 → 183 from the new
  gate script joining the globs).

## §7. Parent verification and verdict — PASS (2026-11-30 ~22:55 WIB)

### §7.1 Tallies (parent's own runs, logs `~/workspace/m155-logs-v/`)

- Own `cargo build --offline` debug + release, both exit 0 — shas
  reproduce the builder's exactly (`b842c94c…` / `dda30a38…`).
  Parent copies preserved in `m155-logs-v/` (`veyra-m155-debug` /
  `veyra-m155-release`, shas verified equal).
- Gate on the parent binary: **12/12**, exit 0. Negctl vs the
  preserved M154 parent binary (sha `ab5075e8…` verified
  pre-swap, `pgrep -x veyra` clean): **0/12**, exit 1, all 12
  checks failed; M155 binary restored cmp-identical first try.
- Battery: default **1773/0**, realtext **1793/0** as-run (no
  flake this time), nodefault **1773/0**, stub **66/0**, TND
  **103/47** (failed set diffed vs M154 — IDENTICAL), fuzz
  **2000/2000** (slowest 1013 µs), M11 ✓✓, cross-check **5508**.
  Delta vs M154: +6/+6/+6/+0 (the six new `veyra-bidi` unit
  tests). `veyra-js --lib` **248/248**, `veyra-bidi --lib`
  **87**, `veyra-devtools --lib` **8/8**.
- Regressions **183/183** (the new gate passes inside the run
  too: `reg-bidi-puppeteer-user-context.mjs.log` 12/12). Raw
  **16/16**. Gate 3 **23/23**. Probes modern **11/11 both** (22
  `firstFailure` hits per log across both spellings, all 11
  sites verified including web.dev), old **3/3**. jscompat
  **BiDi 80/0/0, CDP 80/0/0, cross-path 6/6**, DEFERRED 0.
- CDP stays **91 methods / 16 domains**, BiDi **39 arms** — no
  new commands, payload fields only.

### §7.2 Code read (parent)

- `actor.rs`: the ten new `browser_context_id: String` variant
  fields are exactly the §1 list (LoadFired,
  NavigationStarted, NavigationCommitted, DomContentLoaded,
  NavigatedWithinDocument, ContextsRecreated, NetworkEvents,
  FetchPaused, ResponsePaused, AuthPaused) plus the pre-existing
  `WorkerCreated` precedent. `browser_context_id_for()` resolves
  via `target_info_for(...).browser_context_id.unwrap_or("default")`;
  the hook closures capture the id at install time, never
  resolving inside the sync converter.
- `dispatch.rs`: `"userContext"` stamped at `realm_info_for`
  (:881), the create result (:1941), nine converter arms
  (:3730–:4086, nav ×5 + blocked network + both
  `ContextsRecreated` shapes), and four network sites
  (:4331–:4698). `realm_info_for_worker` has NO `userContext`,
  with a unit test pinning the absence.
- `server.rs`: six arms gain `..` only; no CDP payload changes.

### §7.3 Spec check (parent, own read of the live text)

The builder's §4.2 correction is right and the plan §3.4 was
wrong — the parent verified it from the live W3C BiDi text
fetched 2026-11-30 ~22:2x WIB:
`DedicatedWorkerRealmInfo = { BaseRealmInfo, type: "dedicated-worker", owners: [ Realm ] }`
(no `userContext`), while `WindowRealmInfo` carries
`? userContext` and the "get the realm info" algorithm sets
`userContext` only for the window case. The network
`BaseParameters` nullable rule (`userContext` null iff
`context` null — Veyra always has a context, so always a
string) is also confirmed from the same fetch.

### §7.4 Plan corrections — all owned

1. `FetchPaused` missing from plan §3.1 — its blocked event is
   in scope; field added, defensive build takes it as a param.
   Correct.
2. Worker shape — plan wrong, builder right (parent-verified
   from live text, §7.3). The worker gate check was dropped
   with the citation, not faked.
3. `NetworkEvents` construction sites — plan listed 3, the
   builder found 5 (two more in the `navigate_on_tab_with`
   hook closure). All five carry the field.
4. Gate transport raw WS, not Puppeteer — the plan pinned the
   filename and the checks, not the transport; Puppeteer
   25.19.0 cannot surface the field under test, and the raw-WS
   pattern is the repo's proven one. The filename keeps the
   `puppeteer-*` convention so the regression globs pick it
   up — verified: the new gate ran inside the parent's
   regression run and passed 12/12 there.
5. `createUserContext "wc1"` — Veyra mints `ctx-N`; the gate
   reads the minted id and asserts that exact string. The
   literal `"wc1"` survives only in the converter-level unit
   tests as a synthetic id.
6. Negctl check-12 subtlety — the first run scored 1/12
   because `contextCreated` already carried the field
   pre-M155; the check was strengthened to exclude it and both
   runs were re-done cleanly (12/12 new, 0/12 old). The
   parent's own negctl run, made after the fix, scored 0/12
   directly.

### §7.5 Notes

- `location.pathname` does not reflect `history.pushState`
  (pre-existing engine behavior, out of scope — carried as a
  named follow-up, not a bug of this milestone).
- One builder exec was interrupted by a service restart
  mid-negctl; the builder re-verified state (logs, shas,
  `pgrep`) and re-ran both gate runs cleanly. The parent's own
  runs are independent and green.
- The gate's raw-WS transport is consistent with the M150
  hybrid rule (raw WS is where wire-level assertions live).

### §7.6 Verdict: PASS.

M155 closes the deferred userContext bundle from the 2026-11-30
daily research. The `userContext` gap is now closed on every
payload that carries a `context` — except `DedicatedWorkerRealmInfo`,
which the spec gives no such field (a deliberate non-gap, pinned
by unit test).
