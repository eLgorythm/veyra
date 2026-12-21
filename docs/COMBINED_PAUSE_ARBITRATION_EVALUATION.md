# M165 EVALUATION — Combined-mode pause arbitration (chain item 9)

**Status:** builder in progress (2026-12-05). Plan: `docs/M165_PLAN.md`.
El gassed item 9 on 2026-12-05 10:17 WIB, ahead of document.write Tier 2.

## §0. Audit verification (builder, 2026-12-05)

Every cited file:line in plan §0 was re-read. The audit holds, with
the deltas below (all confirmed by reading the code, not by trust).

### §0.1 The pause plumbing — confirmed

- The engine thread BLOCKS in the fetch hook until a pause resolves
  (`crates/veyra-devtools/src/actor.rs`, `install_interception_hook`
  ~:3721; the hook consults unconditionally when armed — no URL
  filtering in the engine: the document consult at
  `crates/veyra-engine-api/src/lib.rs:5452/5509`, the response
  consult :5700, the subresource consults :5827/:6646).
- Each pause carries ONE `decision_tx`
  (`actor.rs:191/:224/:258`); the hook creates the channel per
  consult (`actor.rs:3737`) and blocks on
  `decision_rx.recv().unwrap_or_else(|_| cont())` (:3817). The
  first decision sent wins; the receiver drops when the hook
  returns.
- The actor broadcasts every pause to BOTH servers; each CDP
  connection runs the arms in `Connection::event_texts`
  (`server.rs:5928`); each BiDi connection runs them in its own
  drain loop (`crates/veyra-bidi/src/server.rs:824`,
  `drain_broadcast_events`, called at :693/:729).
- The hook is installed only while the actor's shared
  `interception_enabled` refcount (`actor.rs:1046`) is > 0.
- `veyra-bidi` depends on `veyra-devtools` (`dispatch.rs:37`
  imports `TargetEvent` from `veyra_devtools::actor`;
  `InterceptDecision`/`InterceptPhase` arrive via the
  `veyra_engine_api` re-export of `veyra_resource`). The
  `combined.rs` doc comment ("the two server crates do NOT
  depend on each other") is stale in exactly the direction
  plan §0.1 says. One actor, one broadcast channel, shared by
  both servers in `veyra both` (combined.rs docs). Tab ids are
  monotonic and NEVER reused (`crates/veyra-core/src/browser.rs:121,
  :165-166` — `next_tab_id` only increments; `close_tab` never
  rewinds it), so a matcher keyed by a destroyed target id can
  never match a future pause.

### §0.2 The six auto-continue sites — confirmed

| # | Site | Today's rule |
|---|------|--------------|
| A1 | CDP `ResponsePaused` arm (`server.rs:6555`) | auto-continue ALWAYS (`let _ = decision_tx.send(cont())`) |
| A2 | CDP `AuthPaused` arm (`server.rs:6680`) | auto-continue iff no session emitted AND `!is_auth_enabled(target)` (M146 refcount fix) |
| B1 | BiDi `FetchPaused` arm (`dispatch.rs:3627`) | auto-continue iff own match empty |
| B2 | BiDi `ResponsePaused` arm (`dispatch.rs:3704`) | auto-continue iff own match empty |
| B3 | BiDi `AuthPaused` arm (`dispatch.rs:3815`) | auto-continue iff own match empty |
| — | CDP `FetchPaused` arm (`server.rs:6467`) | NEVER auto-continues (emits only to `fetch_matches` sessions) |

- The R4 comment at `dispatch.rs:3622` ("the pause belongs to
  another session, which answers it") is wrong in exactly the
  M146 §5.3 way: the immediate `cont()` wins, the real answer
  is dropped. Gate check 7 reproduces it.
- The R5 false-`{}` hole is real: CDP `take_pending`
  (`server.rs:1443`) removes the entry, so a second answer
  from the SAME session errors honestly — but a second answer
  from ANOTHER session passes its own pending lookup and hits
  `let _ = tx.send(...)` (`dispatch_fetch_action`
  :1494/:1526/:1545/:1591) and gets `{}`; BiDi the same at
  `dispatch.rs:5489` (`tx.2.send(decision)` after
  `pending.remove` at :5480).

### §0.3 Exact register/unregister site enumeration

**CDP — the refcount transitions are SEVEN, not the six the
plan §0.1 lists** (the plan names 1399/1418/1429/1612/5513/5992
and omits the seventh):

| Site | `server.rs` line | Transition |
|---|---|---|
| `detach_session` | :1399 | −1 (named session) |
| `resolve_all_pending` | :1418 | −1 per named session (disconnect) |
| `resolve_all_pending` | :1429 | −1 (default session, disconnect) |
| `Fetch.disable` (`dispatch_fetch_action`) | :1612 | −1 |
| `Fetch.enable` | :5513 | +1 on the 0→1 transition only |
| target-destroy arm | :5992 | −1 per named session |
| target-destroy arm | :6037 | −1 (default session) |

(The plan's "M146 seven" count is right; its §0.1 listing
dropped :6037. The registry rides all seven.)

**BiDi — `set_interception_enabled` sites** (`dispatch.rs`):
:392 (`resolve_session_intercepts` armed drain — session.end
AND the connection-close path, `server.rs:813/:1059/:1070`),
:479/:482 (`rearm_session` — called from :3509, the `Created`
arm where intercepts with `contexts: None` gain the new
target, and from :5115, `network_add_intercept`), :5191
(`network_remove_intercept`'s own disarm loop — remove does
NOT call `rearm_session`). The add/remove dispatch arms are
at :199/:202; the fns are `network_add_intercept` :5006 and
`network_remove_intercept` :5127.

**Other line deltas:** `auth_enabled` is `server.rs:117`
(plan said :118); `set_auth_enabled` :145; `fetch_matches`
:1202; `resolve_pending_to_continue` :1216; BiDi
`matching_intercept_ids_for_phase` :405,
`matching_intercept_ids` :447; BiDi drain sites
:389 (inside `resolve_session_intercepts`), :3547
(`Destroyed` arm — pending drain only; the session survives
and the refcount is NOT touched there, so the registry
mirrors that: no unregister on destroy), :5164–:5191
(removeIntercept disarm).

### §0.4 What is NOT broken — confirmed, untouched

- `interception_enabled` refcount and the M146 `auth_enabled`
  refcount (`server.rs:117`, seven sites above) stay as-is.
- `resolve_pending_to_continue` drains (CDP :1216, BiDi
  :389/:3547/:5164) stay the fail-open backstop and keep
  `let _ =`.
- CDP never answers response pauses; BiDi never answers a
  pause outside its armed phases.
- No new blocked event type is introduced (M64 pump rule
  satisfied trivially — no new event is added anywhere in
  this milestone).

### §0.5 Gate-construction notes (builder's judgment, plan's intent kept)

- **Check 9 ("both armed, neither matches"):** "BiDi intercept
  for `/other`" cannot be a URL pattern — Veyra's
  `network.addIntercept` REJECTS `urlPatterns`
  (`dispatch.rs`, addIntercept: "urlPatterns are not
  supported"). The gate therefore scopes the BiDi intercept
  to a DIFFERENT browsing context (a second tab): the
  intercept covers target B, the navigation runs on target A.
  `would_emit(A, …)` then sees only the CDP matcher
  (patterns `/other` vs `/plain` → false) and the BiDi
  matcher registered under B (never consulted for A) → false
  → the pause resolves. This is the only construction in
  which "neither matches" is expressible on the BiDi side.
- **Check 10, second half:** the plan's literal wording
  ("navigate `/plain` AGAIN on a fresh BiDi connection with
  no intercept") cannot observe a leaked matcher — with
  nothing armed the hook is not installed at all, so no pause
  exists to consult the registry, and the navigation resolves
  whether or not the dead session's matcher leaked. The gate
  therefore arms a `responseStarted`-only intercept on the
  fresh connection: the request-phase pause then exists and
  consults the registry; a leaked `beforeRequestSent`
  matcher from the dead session would make `would_emit`
  true and hang the navigation, while a clean unregister
  lets it resolve. The first half (detach mid-pause resolves)
  is as specified.
- **Check 3 observable (REVISED after the probe):** the plan
  lets the builder pick the observable; the first pick — an
  in-page `fetch('/img.png')` `.status` — does NOT work. A
  probe (`~/workspace/m165-logs/diag-check3.log`,
  `crates/veyra-bidi/tests/client/diag-m165-check3.mjs`)
  shows a fetch()-initiated response NEVER pauses: its
  `responseStarted` arrives with `isBlocked: false` (fixture
  hits prove it reached the network: `/img.png` 1,
  `/img.png?fetch=1` 1), while loader subresources pause
  normally. Fetch response-phase interception is a known open
  follow-up ("JS fetch() interception both phases"), engine
  behaviour, out of scope (§6 forbids touching the hook).
  The gate therefore asserts the `<img>`'s `naturalWidth`
  (0 when the 418 override applied — the image fails to
  decode — 1 on a real 200). The discrimination is
  preserved: on M164 the CDP auto-continue stands the real
  200 and naturalWidth is 1 (negctl check 3 fails with
  `imgWidth=1`). The fetch stays in the fixture page with a
  distinct query (`?fetch=1`, so it cannot hit the img's
  cache entry — Veyra's cache ignores `no-store`) as a
  liveness check only; its 200 is recorded in the detail
  string, never asserted.
- **CDP-only non-matching `FetchPaused` (CORRECTED by the
  §4.6 probe):** the audit claimed the CDP arm has no
  fail-open fallback and a pause with no matching CDP
  session leaves the engine blocked (pre-existing M50
  shape). The probe disproved it: a non-matching pattern
  RESOLVES — the arm drops `decision_tx` when nothing
  matches, the channel closes, and the hook fails open
  with `cont()`. Only a MATCHING session that never answers
  blocks, which is the CDP protocol's own shape. The M165
  deadlock proof (§4) therefore also covers CDP-only mode
  for the non-matching case; plan §6 still forbids touching
  the arm. (Probed empirically during this build — see
  §4.6.)

## §1. Design as built (D1–D4)

### D1 — Registry + `PauseDecision` (`actor.rs`)

- `PauseSide` (`actor.rs:1071`, `Cdp`/`Bidi`), `PauseQuery`
  (`:1082`, `{target_id, phase: InterceptPhase, url}`,
  `Clone`+`Debug`), `PauseMatcher =
  Arc<dyn Fn(&PauseQuery) -> bool + Send + Sync>` (`:1090s`).
- `PauseMatcherRegistry` (`:1108`): `Mutex<HashMap<(u64,
  PauseSide, String), PauseMatcher>>`; `register` replaces
  (never stacks — a re-enable with different patterns cannot
  leave the old pattern answering), `unregister`,
  `unregister_session` (drops everything one session holds),
  `would_emit(target, phase, url)` (`:1147`) — clones the
  candidates out of the lock before calling them, so a
  matcher can never deadlock the registry. `Debug` is
  hand-written (a closure has no `Debug`): it prints the
  entry count only. Held as `EngineActor::pause_matchers:
  Arc<PauseMatcherRegistry>` (`:1062`), created in `start()`
  (`:1226`); the actor exposes `register_pause_matcher` /
  `unregister_pause_matcher` /
  `unregister_pause_matchers_for_session` / `would_emit_pause`
  (`:1304–:1332`), and re-exports the five new types from
  `crates/veyra-devtools/src/lib.rs:18–19`.
- `PauseDecision` (`actor.rs:1184`, `Debug`+`Clone`): wraps
  the `mpsc::Sender<InterceptDecision>` plus an
  `Arc<AtomicBool>` claim flag. `send` (`:1199`) claims
  (swap `false`→`true`) and sends iff it claimed; a later
  send returns `false` WITHOUT sending. Claim-then-send is
  airtight: the first claimer always finds the receiver
  alive, because the hook blocks in `recv()` until a decision
  arrives or every sender drops — a send can therefore only
  fail after a claim, never before it. The hook wraps the
  channel once (`actor.rs:3937`:
  `let decision_tx = PauseDecision::new(decision_tx);`) and
  all three `TargetEvent` variants carry `decision_tx:
  PauseDecision` (`actor.rs:192/:225/:259`). The engine keeps
  receiving on the same mpsc `Receiver` — no engine change.
- **CDP registry key (the open question from the audit,
  resolved by reading `Session::new`):** `Session::new`
  mints `context_id` from process-wide `NEXT_CONTEXT_ID`
  (`server.rs:77`, `fetch_add`), so EVERY session — named or
  default — has a unique `context_id`, never reused. Two
  default sessions on one tab (two page connections) therefore
  do NOT collide under the key `context_id.to_string()`. No
  `Connection`/`Session` struct change was needed.

### D2 — The auto-continue rule (all six sites)

- **A1** (CDP `ResponsePaused`, `server.rs:6679–6695`):
  auto-continue iff `!would_emit_pause(target, Response,
  url)`. CDP never registers a response matcher, so this
  consults BiDi matchers only.
- **A2** (CDP `AuthPaused`, `server.rs:6820–6830`): the M146
  condition unchanged (`!emitted &&
  !is_auth_enabled(target)`) AND `!would_emit_pause(target,
  Auth, url)`.
- **B1/B2/B3** (BiDi `FetchPaused`/`ResponsePaused`/
  `AuthPaused`, `dispatch.rs:3696/:3783/:3903`): in the
  `matching.is_empty()` branch, auto-continue iff
  `!would_emit_pause(target, phase, url)` — covering the CDP
  side AND other BiDi sessions (R4). The wrong R4 comment at
  `:3622` is replaced with the correct rule.
- CDP `FetchPaused` (`server.rs:6467`): unchanged, never
  auto-continues.

### D3 — First decision wins, loser told

- CDP `dispatch_fetch_action` (`server.rs:1575/:1612/:1635/
  :1685`): the four sends (`continueRequest`,
  `fulfillRequest`, `failRequest`, `continueWithAuth`) return
  `(INVALID_PARAMS, "Interception {id} already resolved")`
  when `send` returns `false`. `take_pending` now returns
  `PauseDecision` (`server.rs:1532`); `pending_interceptions`
  is `HashMap<String, PauseDecision>`.
- BiDi `network_decision_inner` (`dispatch.rs:5590–5595`):
  on `false`, `BidiError::invalid_argument("Interception
  {id} already resolved")`. The pending table's channel type
  is `PauseDecision` (`session.rs:86`).
- Auto-continue and drain sites keep `let _ =` (they report
  to no client).

### D4 — Registration discipline

- **CDP** (`server.rs`): `cdp_pause_matcher` (`:1331`) is
  built from the arm's own predicate — `fetch_patterns_match`
  (`:1320`, the same function `Session::fetch_matches` now
  calls, so matcher and arm cannot disagree) for the request
  phase, the `fetch_handle_auth` flag (target-wide, NOT
  URL-filtered) for auth, never for response. Register at
  `Fetch.enable` (`:5640s`, via `Connection::
  register_pause_matcher`, `:1494` — after the session update,
  so a re-enable re-registers the new patterns/flag);
  unregister at all six −1 sites: detach (`:1428`),
  disconnect drain named (`:1454`) + default (`:1472`),
  `Fetch.disable` (`:1710`), target-destroy named (`:6101`)
  + default (`:6153`). The `Connection::
  unregister_pause_matcher` helper was deleted as unused —
  the six sites call the actor directly with the session's
  `context_id` (several sites hold a moved-out session or a
  bare `context_id`, not a `SessionKey`).
- **BiDi** (`dispatch.rs`): `bidi_phase_name` (`:466`) maps
  the three phase strings to `InterceptPhase`;
  `refresh_pause_matchers` (`:484`) unregisters the whole
  session then registers one matcher per armed target, the
  phase set snapshotted from the session's intercepts (a
  `Vec<InterceptPhase>` — the enum has no `Hash`, so no
  `HashSet`). Called at the end of `rearm_session` (`:547`
  — covers `network.addIntercept` via `:5115` and the
  `Created` arm via `:3509`, where `contexts: None`
  intercepts gain new targets) and at the end of
  `network_remove_intercept` (`:5292` — remove does NOT call
  `rearm_session`, its disarm loop is its own); and
  `unregister_pause_matchers_for_session` in
  `resolve_session_intercepts` (`:400` — session end AND the
  connection-close path). The `Destroyed` arm (`:3547`) is
  deliberately untouched — it mirrors the refcount (no
  unregister on destroy); a stale matcher for a dead target
  id is unreachable because tab ids are never reused, so
  the accumulation is bounded by dead targets and each entry
  is one small closure (noted, not fixed — §5).
- **No other files changed:** no engine change, no
  `CombinedServer` change, no new CDP methods, no new
  blocked event type.

## §2. Gate construction

- Script:
  `crates/veyra-bidi/tests/client/puppeteer-combined-pause-arbitration-bidi.mjs`
  (one `veyra both --cdp-port 0 --bidi-port 0`, debug binary;
  `VEYRA_BIN` env override for the negctl — the script
  otherwise uses the relative `../../../../target/debug/veyra`).
  Puppeteer BiDi owns the main tab, Playwright CDP attaches
  to it (`context.newCDPSession(page)`), raw-WS BiDi
  connections do the protocol-precise answers. Fixture:
  `/plain` (echoes `location.search`), `/other`, `/basic`
  (Basic 401 → `SECRET-MARKER`), `/img.png` (1px PNG),
  `/plain-img` (img + fetch with `?fetch=1`), `/blank`;
  all `cache-control: no-store` (which Veyra's cache
  ignores — see §5).
- Deviations from the plan's literal text (semantics kept):
  (a) CDP `Fetch.enable` patterns are OBJECTS
  `{urlPattern, requestStage: "Request"}` — Veyra rejects
  plain strings (`"patterns need a urlPattern"`,
  `server.rs:5600s`); the M146 gate uses the same form.
  (b) Check 9's BiDi intercept is scoped to a second tab
  (no `urlPatterns` in `addIntercept`). (c) Check 10's
  second half arms a `responseStarted`-only intercept (a
  no-intercept second nav cannot observe a leaked matcher).
  (d) Check 6's answers are sequenced CDP-first (the BiDi
  side waits for `cdpAnswered` before answering).
  (e) Check 3's observable is the img's `naturalWidth`, not
  the fetch status (§0.5, revised).
- Harness hardening found during the build (two failures
  before the gate went green — both harness, not engine):
  (i) the first run died after check 3 because the document's
  own response pause was never answered (the handler only
  answered `/img.png` pauses) and the cleanup never ran —
  every check's teardown is now in `finally`, `resetPage`
  never throws, and the outer `finally` races closes against
  a 5s timer; (ii) the answer loops answer EVERY blocked
  event (a favicon fetch would otherwise leave an unanswered
  pause hanging the engine thread for the next navigation).
  The gate is total: all 10 checks run even if an earlier
  one fails; every evaluate is total (try/catch, and raced
  against a 2s timer where a pause could still be open).

## §3. Gate results

### §3.1 On the M165 binary — 10/10 (2026-12-05, ~3 s)

Binary: debug `3dfe0e2c78a8a09004c71d7d33189f5418651cbca489c34b9122367272ca4ad8`
(saved `~/workspace/m165-logs/veyra-debug-m165`).
Log: `~/workspace/m165-logs/gate-m165.log` /
`gate-m165.err` — exit 0, `{"ok":true,"passed":10,"failed":[]}`.

| # | Check | Result |
|---|---|---|
| 1 | Request, CDP armed only | PASS (CDP override `via=cdp` applies) |
| 2 | Request, BiDi armed only | PASS |
| 3 | Response, BiDi armed only | PASS (`naturalWidth` 0, 418 applied) |
| 4 | Auth, CDP armed only | PASS (200 + `SECRET-MARKER`, exactly 1 `authRequired`) |
| 5 | Auth, BiDi armed only | PASS (same, mirror) |
| 6 | Both armed, request | PASS (CDP override wins; loser `invalid argument` "already resolved") |
| 7 | Within-BiDi race | PASS (armed override applies; unarmed session emitted nothing) |
| 8 | Neither armed | PASS |
| 9 | Both armed, neither matches | PASS (no hang) |
| 10 | Detach mid-pause | PASS (drain resolves; second nav resolves, response pause answered) |

### §3.2 Negative control vs the M164 binary — 3/10 {2, 8, 9}

Binary: `~/workspace/m164-logs/veyra-debug-m164`,
sha `e6e21824ec9ebf311794a741c0c89ce6eab35cce506c8eaff8f395b9cd2bcd03`
(verified before the run; the M165 `target/debug/veyra` sha
is unchanged after it — `3dfe0e2c…`). Logs:
`~/workspace/m165-logs/negctl-m165.log` /
`negctl-m165.err` — exit 1.

| # | Check | M164 result | Fails for the race? |
|---|---|---|---|
| 1 | Request, CDP only | FAIL — body `PLAIN`, no override | Yes (R2: BiDi pre-empts CDP) |
| 2 | Request, BiDi only | PASS | — (pin) |
| 3 | Response, BiDi only | FAIL — `imgWidth=1` (real 200) | Yes (R1: CDP pre-empts BiDi) |
| 4 | Auth, CDP only | FAIL — `authCount=1`, status 401 | Yes (R3: BiDi pre-empts CDP) |
| 5 | Auth, BiDi only | FAIL — `authCount=1`, status 401 | Yes (R3 mirror: CDP pre-empts BiDi) |
| 6 | Both armed, request | FAIL — loser `{}` (false success), body `PLAIN` (neither override applied) | Yes (R2 + R5: BiDi `cont()` wins; both answers are silent no-ops) |
| 7 | Within-BiDi race | FAIL — body `PLAIN` | Yes (R4: unarmed pre-empts armed) |
| 8 | Neither armed | PASS | — (pin) |
| 9 | Neither matches | PASS | — (deadlock guard holds on both) |
| 10 | Detach mid-pause | FAIL — first half passes (drain resolves), second half `respAnswered=false` | Yes (R1, same mechanism as check 3: CDP's A1 auto-continue resolves the response pause before the fresh BiDi connection ever sees a blocked event) |

**The plan expected 4/10 {2, 8, 9, 10}; the measured set
is 3/10 {2, 8, 9}.** The difference is check 10's second
half: the plan assumed the response pause would reach the
fresh BiDi connection on M164, but A1's unconditional
auto-continue pre-empts it — the same race check 3 pins.
Every failing check fails FOR THE RACE, and every passing
check passes for a reason that can be named (table above).
The plan's §4 caveat anticipates exactly this ("the plan's
expectation has been wrong before"); the parent adjudicates
in §7.2.

## §4. Deadlock proof (the §5/D2 obligation, written out)

Claim: when NEITHER side would emit for a pause, at least
one side auto-continues — so no pause can hang the engine
for lack of a decider. (`would_emit(target, phase, url)`
false means: no CDP matcher and no BiDi matcher matches
this target+phase+url.)

- **`FetchPaused` (request phase).** Every BiDi connection
  runs the B1 arm. If a connection's own match is empty AND
  `would_emit` is false, it auto-continues. If `would_emit`
  is false, then EVERY BiDi connection's own match is empty
  (a non-empty own match would make `would_emit` true), so
  every BiDi connection auto-continues — in particular the
  first one to process the broadcast resolves the hook. The
  CDP side never auto-continues `FetchPaused`, and never
  needs to: a BiDi arm always exists in combined mode and in
  BiDi-only mode. (CDP-only mode: see §4.6 — the non-matching
  case resolves via the `decision_tx` drop, not via a BiDi
  arm; the only CDP-only block is a MATCHING session that
  never answers, which is the CDP protocol's own shape.)
- **`ResponsePaused`.** The CDP A1 arm auto-continues
  exactly when `would_emit` is false for the response phase.
  CDP never registers a response matcher, so the consult is
  purely over BiDi matchers — and if a BiDi matcher matched,
  that BiDi connection's own B2 arm emits the blocked event
  instead of auto-continuing. Either the CDP arm or a BiDi
  arm answers: no hang. (In BiDi-only mode there is no CDP
  connection at all, so the B2 arms decide alone: empty own
  match + `would_emit` false → auto-continue.)
- **`AuthPaused`.** Both arms fire exactly when the other
  side would not emit. CDP: `!emitted &&
  !is_auth_enabled(target) && !would_emit_pause(Auth)`. The
  CDP "would emit" is target-wide (the `handleAuthRequests`
  flag, not URL-filtered) — so a CDP-armed pause is always
  emitted by CDP (`emitted` true → no auto-continue, the
  session answers). If no CDP session is auth-armed AND no
  BiDi auth matcher matches, `would_emit` is false and the
  CDP arm auto-continues; symmetrically every BiDi B3 arm
  auto-continues under the same condition. If exactly one
  side would emit, that side's arm emits and the other side
  waits (its `would_emit` is true) — the emitting side
  answers. No case leaves all arms waiting.
- **The both-armed-but-non-matching case (check 9)** is the
  concrete guard: CDP patterns `/other` vs URL `/plain` →
  false; BiDi intercept scoped to another target → the
  matcher for this target does not exist → `would_emit`
  false → the BiDi B1 arm auto-continues. Gate check 9
  passes on both binaries (no hang) — the proof's
  observable.
- **Matcher staleness cannot break the proof.** A matcher
  is registered exactly when its session is armed and
  unregistered on every disarm transition (D4). The one
  exception is the `Destroyed` arm, which does not touch
  the registry — but a destroyed target's id is never
  reused, so a stale matcher for it can never match a
  future pause (it only makes `would_emit` true for a
  target id that will never pause again — harmless, and
  bounded: one entry per dead target). A matcher that
  wrongly returns TRUE can only delay a pause until its
  session answers — and the session is armed, so it does
  answer (or its disconnect drains it). A matcher that
  wrongly returns FALSE is the dangerous direction (an arm
  auto-continues while the other side would have answered)
  — and that direction is excluded by the D1 invariant
  (the matcher IS the arm's predicate) plus the gate,
  which pins the agreement on checks 1–7 and 9.

### §4.6 CDP-only non-matching `FetchPaused` probe

Ran 2026-12-05 on the restored M165 binary (`~/workspace/m165-logs/probe-46.log`,
`probe-46b.log`; temp scripts deleted after use). CDP-only `veyra devtools`
process, `Fetch.enable` via a Playwright CDP session, navigate to a local
fixture:

- **Non-matching pattern** (`*://never-matches.example/*`): navigation
  **RESOLVED** in ~1.5 s. The §0.5 audit claim ("pre-existing M50 hang
  shape — the CDP arm has no fail-open fallback") is **wrong**. The
  fail-open is the `decision_tx` drop: the `FetchPaused` arm
  (`server.rs:6630–6656`) inserts the decision sender only into
  matching sessions' `pending_interceptions`; when nothing matches, the
  arm's `PauseDecision` is dropped at the end of the arm, the last sender
  closes the channel, and the hook's `recv()` fails over to `cont()`
  (`actor.rs:3937` — the same fail-open the M165 `PauseDecision` unit
  test `pause_decision_drop_closes_channel` pins). The M50 comment
  (`server.rs:6606–6612`, "if it did [no receiving session], the engine
  thread would block forever") is therefore inaccurate — the drop IS the
  fail-open. Comment fix deferred as a follow-up (D7): correcting it
  now would touch `server.rs` after the binaries were fixed and
  sha-pinned.
- **Matching pattern, no answer** (`*`, control probe): navigation
  **BLOCKED** — `goto` timed out after 8 s. This proves the hook IS
  installed and consults when armed: the event is emitted to the
  matching session, nobody answers it, and the engine thread blocks.
  So the CDP-only boundary is narrower than the audit assumed: a
  non-matching `FetchPaused` never hangs; only a matching session that
  never answers hangs — which is the CDP protocol's own shape (the
  client asked to intercept and then didn't answer), not an M165 gap.
- **Consequence for the §4 proof:** the proof is stronger than stated.
  Beneath the per-arm auto-continues sits a last-resort guarantee: a
  pause whose decision is stored by NO arm and sent by NO arm is
  continued by the drop. A hang requires a stored-but-unanswered
  decision — i.e. an armed session that never answers — which is outside
  the proof's scope (a client-side failure, not an arbitration failure).

## §5. Deviations, defects, follow-ups

- **D1 (gate shape):** CDP `Fetch.enable` patterns are
  objects, not plain strings (§2a); check 9 scopes the
  BiDi intercept to a second tab (§2b); check 10's second
  half arms a `responseStarted`-only intercept (§2c); check
  6 sequences CDP-first (§2d); check 3's observable is the
  img's `naturalWidth` (§2e). None changes the semantics
  under test; each is recorded in the gate header.
- **D2 (negctl expectation):** measured 3/10 {2, 8, 9},
  plan expected 4/10 {2, 8, 9, 10} — check 10's second half
  needs the A1 fix (§3.2). For the parent's §7.2.
- **D3 (new unit tests, all in `actor.rs`):** 4 tests —
  `pause_registry_would_emit_matrix` (both-armed matrix
  incl. neither-matches → false, one-side → true, target
  scoping, unregister, session drop),
  `pause_registry_register_replaces` (re-register replaces,
  never stacks), `pause_decision_first_send_wins` (first
  send true, second + clone false, receiver gets exactly
  the first), `pause_decision_drop_closes_channel`
  (drop closes the channel — the hook's fail-open path).
  Battery totals must move by exactly +4 (all in
  `veyra-devtools` lib). During the build one test hung the
  suite: `rx.recv()` blocks while ANY sender is alive — the
  test now drops both senders before asserting the channel
  is empty. (A builder-side test bug, not an engine defect.)
- **D4 (incidental cleanups, no behaviour change):**
  `server.rs` drops the now-unused `mpsc` import (its last
  use was `take_pending`'s return type); `session.rs` drops
  the unused `mpsc` import; `dispatch.rs` `PauseDecision`
  is used via the top-level import (the fully-qualified
  annotation in `resolve_session_intercepts` was shortened
  to kill an unused-import warning in non-test builds).
- **D5 (pre-existing warnings, untouched):** `cargo check
  --workspace` shows only pre-existing `veyra-js` warnings
  (`parent_node` unused import, `unused mut` in
  `bindings.rs`/`observer.rs`, dead fields in `form.rs`/
  `collection_bindings.rs`) and one in engine-api tests
  (`CallArgument` unused). None in the M165 files.
- **Finding F1 — fetch() responses never pause at the
  response phase (engine behaviour, NOT fixed here):**
  probe `~/workspace/m165-logs/diag-check3.log`: a
  fetch()-initiated response's `responseStarted` arrives
  with `isBlocked: false` while loader subresources pause
  normally (fixture hits: `/img.png` 1,
  `/img.png?fetch=1` 1 — the fetch reached the network).
  This is the known open follow-up "JS fetch() interception
  both phases + cache bypass". It is out of M165 scope (§6:
  no engine-hook change). The gate works around it with
  the img observable (§2e). Recommend carrying F1 to the
  chain's follow-up list, not to a new milestone on its
  own.
- **Finding F2 — Veyra's cache ignores `no-store`:**
  `grep no-store` over engine/resource/core finds nothing.
  Known as M62 deviation (e); the gate works around it
  with a distinct fetch query. Not fixed here.
- **D6 (regression gate expectation updated — M64 raw auth,
  Phase F):** `raw-network-auth-bidi.mjs` failed 16/17 on the
  first raw run: `F-s2-completed-401` (got 200) and `F-hits`
  (`/basic` 9 vs 8), reproduced identically on an isolated
  re-run (80 OK / 2 FAIL, deterministic — not a flake). Root
  cause is the M165 design working as intended, not a
  regression: s1's auth intercept has NO `contexts`, so the
  M63 auto-arm covers tab D (created by s2 AFTER the add —
  the spec's non-snapshot model, `dispatch.rs:3547–3565`),
  and M165 D2 makes s2 WAIT for s1's answer instead of
  auto-continuing past it. D therefore completes 200 via
  s1's `provideCredentials`; s2 still sees no blocked event
  (`F-s2-no-auth-required`, `F-s2-no-blocked-brs` pass).
  The pre-M165 401 pinned the R3 race (s2's synchronous
  auto-continue beating s1's network round-trip) — the same
  shape gate check 7 pins the other way. Updated Phase F:
  `F-s2-completed-200-s1-answers`, hits `/basic` 9, with an
  M165 comment in the script header. Raw re-run: **17/17**.
  For the parent's §7 adjudication.
- **D7 (follow-up — M50 comment now proven inaccurate):**
  the `FetchPaused` arm comment (`server.rs:6606–6612`,
  "if it did [no receiving session], the engine thread
  would block forever") is disproved by the §4.6 probe —
  the `decision_tx` drop IS the fail-open. Correct the
  comment in a later milestone (not done here: it would
  touch `server.rs` after the binaries were fixed and
  sha-pinned).
- **Note N1 — `Destroyed` arm matcher accumulation (§1,
  D4):** a matcher for a destroyed target is never
  unregistered (mirrors the refcount). Harmless by the
  never-reused-id argument and bounded, but if tab
  creation/destruction ever churned at scale the registry
  would grow one small entry per dead target. A
  `register`-time prune of dead-target entries would close
  it; not done here (no evidence of churn, and the arm's
  contract is to mirror the refcount exactly).

## §6. Acceptance tally (builder-measured)

- Gate: **10/10** (§3.1). Negctl: **3/10 {2, 8, 9}** (§3.2,
  adjudication for §7.2 — plan expected 4/10; check 10's
  second half needs the A1 fix).
- M153 gate: **44/44** (`playwright-ax-tree.mjs`,
  `m153-gate.log`). M163 gate: **13/13**
  (`playwright-ax-events.mjs`, `m163-gate.log`). M164 gate:
  **16/16** (raw 12/12 `raw-bidi-locate-nodes.mjs` +
  Puppeteer 2/2 `puppeteer-locate-nodes-accessibility-bidi.mjs`,
  `m164-gate-raw.log` / `m164-gate.log`).
- Battery (`battery-*.log`, `battery-progress.txt`): default
  **1852** passed / 0 failed (M164 1848 → +4, exactly the new
  unit tests); realtext **1872** / 0 (1868 → +4); nodefault
  **1852** / 0 (1847 → +5 = +4 new + the M164 nodefault
  flake `m12_probe_layouts_stay_out_of_phases` not firing
  this run — known flake, lives in `veyra-layout`, M164's
  nodefault had it failing); stub **66** / 0 (unchanged);
  TND **104 passed / 47 failed, exit 101 (expected)** — the
  failed set is IDENTICAL to the canonical 47
  (`tnd-expected-failures.txt`, verified by name diff);
  fuzz **2000/2000, 0 panics, slowest 15,774 µs (#0)**;
  M11 style ✓, M11 geometry ✓ (hashes unchanged).
  Cross-check: 1852+1872+1852+66+104 = **5746** (M164 5733,
  +13 = +4/+4/+5/+0/+0).
- Regressions: **232/232** (`regressions.out`). Raw:
  **17/17** (`raw2.out` — after the D6 Phase F update;
  first run 16/17, deterministic, see §5 D6). Gate 3:
  **23/23** (`gate3.out`). jscompat: **80/0/0 + 80/0/0 +
  6/6** (`parent-jscompat-*.log`).
- Lib `veyra-js`: **309/309** (`lib-veyra-js.log`).
  Workspace `--lib`: **952/0** (= M164 948 + 4 new tests,
  `lib-workspace.log`).
- Matrix: **190** — combined-mode pause-arbitration row
  ADDED (VERIFIED, `puppeteer-combined-pause-arbitration-bidi.mjs`
  10/10), md + `TEST_CAPABILITY_STATE.json` agreeing.
- CDP: **92/16 unchanged** (`cdp-count.txt`, parent's
  `count-cdp-parent.py` — 109 strings − 17 events; only the
  region byte offsets moved vs M164).
- Binaries: debug
  `3dfe0e2c78a8a09004c71d7d33189f5418651cbca489c34b9122367272ca4ad8`,
  release
  `156abdece80867cf089a4ed8df55597e86ffbbb215de67e8d65c82bf045a2aac`
  (`~/workspace/m165-logs/veyra-debug-m165`,
  `veyra-release-m165`, `binary-shas.txt`); restored +
  sha-checked after every `cargo test` run.
- Eval doc §§0–6 complete; §7 below (parent, 2026-12-05).

## §7. Parent verification (2026-12-05)

### §7.1 What the parent re-ran itself

All phases run by the parent's own driver
(`~/workspace/m165-logs-v/run-verification.sh`, 11 phases,
`parent-verification-tally.txt`), from the parent's own rebuild:

- **Build:** debug + release rebuilt from the M165 tree; shas
  reproduce the builder's exactly (debug
  `3dfe0e2c78a8a09004c71d7d33189f5418651cbca489c34b9122367272ca4ad8`,
  release
  `156abdece80867cf089a4ed8df55597e86ffbbb215de67e8d65c82bf045a2aac`);
  parent copies saved as `veyra-debug-m165-parent` /
  `veyra-release-m165-parent` and re-verified by sha after every
  `cargo test` run.
- **Gate:** **10/10** (own run, `parent-gate-m165.log`).
  **Negctl** vs the saved M164 binaries: **3/10 {2, 8, 9}** (own
  run, `parent-negctl-m165.log`).
- **Gates-prev:** M153 **44/44**, M163 **13/13**, M164 raw
  `{"ok":true,"steps":12}`, M164 Puppeteer
  `{"ok":true,"steps":2}` (own runs).
- **Battery** (own run): default **1852**/0, realtext **1872**/0,
  nodefault **1852**/0, stub **66**/0, TND **104 passed / 47
  failed, exit 101 (expected)** — the failed set is byte-identical
  to the canonical 47 (name diff, 47/47); fuzz **2000/2000, 0
  panics, slowest 15,295 µs (#0)** parent-measured (builder
  15,774 µs — run-to-run timing on a shared 1.5-CPU VM; the gate
  is the count); M11 style ✓, M11 geometry ✓ (hash tests pass =
  hashes unchanged). Cross-check 1852+1872+1852+66+104 = **5746**
  (M164 5733, +13 = +4/+4/+5/+0/+0).
- **Regressions: 232/232** (own run; +1 vs M164 = the new gate
  script entering the `puppeteer-*.mjs` glob, as designed).
  **Raw: 17/17. Gate 3: 23/23. jscompat: 80/0/0 + 80/0/0 + 6/6**
  (own runs, `parent-jscompat-*.log`).
- **Lib:** `veyra-js` **309/309**, workspace `--lib` **952/0**
  (own runs; +4 vs M164 = the 4 new `actor.rs` unit tests).
- **CDP: 92/16** (own run of `count-cdp-parent.py`: 109 strings
  − 17 events; only the region byte offsets moved vs M164).
- **Matrix: 190, VERIFIED 80** (md row 293 + `TEST_CAPABILITY_STATE.json`
  agree; M164 189/79 → +1 = the new combined-pause row).

### §7.2 Adjudications

1. **Negctl 3/10, not the plan's 4/10 — ACCEPTED.** The plan
   expected check 10 to pass on the M164 baseline; it fails there
   because its second half needs the A1 fix (the response pause is
   pre-empted by CDP's unconditional auto-continue before the fresh
   BiDi connection can see it — the same mechanism as check 3). The
   parent's own negctl run reproduces exactly the builder's failed
   set {1, 3, 4, 5, 6, 7, 10} with the same per-check evidence
   (check 10: `firstHalf=true`, `respAnswered=false`). The plan's
   expectation was wrong in the way its own §4 caveat anticipated;
   the measured 3/10 is the correct baseline. No engine change
   implied.
2. **D6 raw Phase F update — ACCEPTED as correct behavior.** The
   parent's own raw run is 17/17 with the updated expectation. The
   mechanism (s1's context-less intercept auto-arming s2's new tab
   via M63, D2 making s2 wait, s1 answering → 200) is the same
   shape as gate check 7; the old 401 pinned the R3 race this
   milestone closes. The update is a test correction, not a
   weakening: the new expectation asserts the fixed behavior.
3. **§4.6 probe correction — CONFIRMED by code read.** CDP-only
   non-matching `FetchPaused` resolves: the decision channel is
   only recorded into matching sessions' pending tables
   (`server.rs:6630–6656`); with zero matches the sender is
   dropped and the hook fails open. The M50 comment
   (`server.rs:6606–6612`, "the engine thread would block
   forever") is inaccurate for exactly this case → follow-up D7
   (fix the comment in a later milestone; deferred only to protect
   the pinned M165 shas).
4. **Battery deltas — all accounted for.** +4/+4 on
   default/realtext = the 4 new unit tests; nodefault +5 = +4 new
   + the known `m12_probe_layouts_stay_out_of_phases` flake not
   firing this run (lives in `veyra-layout`; M164's nodefault had
   it failing — a flake, not a behavior change). Stub unchanged.
   TND set identical (47/47).

### §7.3 Verification-harness incidents (parent's own, not engine defects)

1. **gates-prev false FAILED (12:21):** the driver grepped for
   `"passed":12` / `"passed":2`, but the M164 gates print
   `{"ok":true,"steps":12}` / `{"ok":true,"steps":2}`. The gates
   had passed; the grep was wrong. Driver fixed, phase re-ran
   clean.
2. **battery false FAILED (12:22):** the driver called
   `./run-battery.sh` (and the other suite drivers) with relative
   paths while cwd was the repo, not the log dir. Fixed to absolute
   `$L/...` paths; battery re-ran clean. Both fixes are
   harness-only; recorded here so a future parent doesn't
   re-diagnose them. Lesson for `AGENTS.md`: the verification
   driver must call suite drivers by absolute path — the repo cwd
   and the log dir are different.
3. **Driver died mid-regressions (~12:35–12:50, gap consistent with
   a VM restart):** the watchdog relaunched it in the foreground
   from a tick (UTC shell — the progress file's second START line
   reads 05:50:55 UTC = 12:50:55 WIB) and it resumed at the first
   unfinished phase, finishing all remaining phases by 13:21 WIB.
   The watchdog then removed itself per its design. **The parent
   was not woken after the tally landed at 13:21 — this DONE report
   only happened because El asked "Gimana" at 16:55.** That is the
   same stall shape as M161: the watchdog owns the phases, but
   nothing owns the §7/wrap-up/report step after the tally. See
   §7.4.

### §7.4 Process notes / follow-ups

- **Watchdog coverage gap (this milestone's own lesson):** the
  watchdog deletes itself once `phase-tally.done` exists, but §7 +
  wrap-up + DONE report are parent work with no owner after that.
  Next milestone: the watchdog's final tick (or the tally phase
  itself) must wake the parent — e.g. the tally phase writes a
  `parent-wakeup-needed` marker the runtime surfaces, or the
  watchdog stays alive until the DONE report is sent. Until that
  exists, the parent must check the log dir after the expected
  finish time instead of waiting for a handoff.
- **D7** (from §7.2.3): fix the inaccurate M50 comment at
  `server.rs:6606–6612` in a later milestone.
- **N1** (§1): `Destroyed`-arm matcher accumulation —
  harmless/bounded; a register-time prune of dead-target entries
  would close it.
- **F1:** fetch() responses never pause at the response phase
  (engine behaviour; = the carried "JS fetch() interception both
  phases + cache bypass" follow-up).
- **F2:** cache ignores `no-store` (known M62 deviation (e)).
- M165 closes the combined-mode auth race and the late-answer
  false-`{}` case (D3) for the cross-session shape; the
  single-protocol override gate (M145 §8) is now substantially
  covered by this gate for the combined mode.

### §7.5 Verdict: PASS

M165 (chain item 9, combined-mode pause arbitration) is DONE and
independently verified. All five races (R1–R5) are closed by the
shipped design; the gate is 10/10 with a 3/10 negative control
whose every failure is the pre-fix behavior; no regression anywhere
in the battery (5746 cross-check), regressions (232/232), raw
(17/17), Gate 3 (23/23), jscompat (80/0/0 both + 6/6), or lib
(952/0); the matrix grows to 190 with VERIFIED 80; CDP stays
92/16.


