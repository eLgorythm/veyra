# M165 PLAN — Combined-mode pause arbitration (chain item 9)

**Goal:** in `veyra both` (M122: one process, one engine, two listeners),
a network/auth pause must be decided by the side that is actually
armed for it — never silently pre-empted by the other side's
auto-continue, and never answered twice with the loser told it won.

**Status:** audit complete (parent, 2026-12-05). El gassed item 9 on
2026-12-05 10:17 WIB, ahead of document.write Tier 2 (still a
separate follow-up, not cancelled). M79 / Bab IV stay parked.

## §0. Audit — what the code actually does today

### §0.1 The pause plumbing (verified by reading the code)

- The engine thread BLOCKS inside the fetch hook until a pause is
  resolved. Each pause (`FetchPaused` / `ResponsePaused` /
  `AuthPaused`, `crates/veyra-devtools/src/actor.rs`) carries ONE
  `decision_tx: mpsc::Sender<InterceptDecision>`. The engine takes
  the FIRST decision sent; any later send is dropped.
- The actor broadcasts every pause to BOTH servers (each server
  subscribes through the actor's broadcast channel). Each CDP
  connection runs the arms in `Connection::event_texts`
  (`server.rs:5928`); each BiDi connection runs them in its own
  drain loop (`dispatch.rs`, `drain_broadcast_events`, M141).
- The hook is installed only while the actor's shared
  `interception_enabled` refcount (`actor.rs:1046`, per target,
  `HashMap<u64, usize>`) is > 0. Both servers call
  `set_interception_enabled` (CDP: `server.rs:1399/1418/1429/
  1612/5513/5992`; BiDi: `dispatch.rs:392/479/482/5191`).
- `veyra-bidi` depends on `veyra-devtools` (actor + `TargetEvent`
  only). Shared cross-server state CAN live in the actor — it is
  the only shared home that already exists. (`combined.rs`'s "the
  two server crates do NOT depend on each other" is stale in that
  direction; the CLI handle still owns no protocol logic.)

### §0.2 The six auto-continue sites — and the three races

| # | Site | Today's rule | What it races |
|---|------|--------------|---------------|
| A1 | CDP `ResponsePaused` arm (`server.rs:6555`) | auto-continue ALWAYS (CDP has no response-stage support) | A BiDi client with a response-phase intercept armed: the CDP `cont()` fires synchronously in its event loop, the BiDi client's answer needs a network round-trip. **Deterministic loss.** |
| A2 | CDP `AuthPaused` arm (`server.rs:6680`) | auto-continue iff NO CDP session anywhere has `fetch_handle_auth` (M146 refcount fix — the WITHIN-CDP race is fixed) | A BiDi client with an auth-phase intercept armed and no CDP flag: BiDi's own auto-continue (B3) fires first. Mirror race in the other direction. (M146 §8, verbatim.) |
| B1 | BiDi `FetchPaused` arm (`dispatch.rs:3627`) | auto-continue iff no intercept matches on THIS session | A CDP client with `Fetch.enable` patterns matching this URL: the BiDi `cont()` fires immediately, the CDP client's `continueRequest`/`failRequest`/`fulfillRequest` is dropped. **Deterministic loss.** |
| B2 | BiDi `ResponsePaused` arm (`dispatch.rs:3704`) | auto-continue iff no response-phase intercept matches on THIS session | Nothing on the CDP side (CDP never answers response pauses) — but see R4 below. |
| B3 | BiDi `AuthPaused` arm (`dispatch.rs:3815`) | auto-continue iff no auth-phase intercept matches on THIS session | A CDP client with `fetch_handle_auth` armed: same shape as B1, other direction. (M146 §8.) |
| — | CDP `FetchPaused` arm (`server.rs:6467`) | NEVER auto-continues (relies on the hook refcount) | Nothing — safe as written. Must stay that way. |

**R4 — the within-BiDi race (same shape, in scope):** each BiDi
connection gets its own copy of the pause. A connection with NO
matching intercept auto-continues immediately, while ANOTHER
connection's client is still answering its blocked event. The
comment at `dispatch.rs:3622` ("the pause belongs to another
session, which answers it") is wrong in exactly the M146 §5.3
way: the immediate `cont()` wins, the real answer is dropped.
Reproduced by gate check 7.

**R5 — the false-`{}` late answer (M146 §8, in scope as D3):**
each receiving session holds its OWN clone of `decision_tx` in
its pending table (CDP `pending_interceptions`,
`take_pending` at `server.rs:1443` — removes the entry, so a
second answer from the SAME session already errors honestly;
BiDi `pending`, removed at `dispatch.rs:5480`). But a second
answer from ANOTHER session passes its own pending lookup and
hits `let _ = tx.send(...)` (CDP `dispatch_fetch_action`
`:1494/:1526/:1545/:1591`; BiDi `:5489` + `Ok(json!({}))`) —
the send fails silently (receiver dropped) and the client gets
`{}` for an answer that never applied. After arbitration both
sides can legitimately be armed for the same pause, so this
stops being theoretical: the loser MUST get an honest error.

### §0.3 What is NOT broken (do not touch)

- The hook-installation refcount (`interception_enabled`) and the
  M146 `auth_enabled` refcount (`server.rs:118`, seven sites)
  stay as-is; the new registry gates ONLY the auto-continue
  decision, never whether the engine pauses.
- `resolve_pending_to_continue` drains (CDP `server.rs:1216`,
  BiDi `dispatch.rs:389` + `:3547` + `:5164` — builder verifies
  the exact set in §0 of the eval) stay the fail-open backstop
  on detach / destroy / disconnect. They keep `let _ =`.
- CDP never answers response pauses; BiDi never answers a pause
  outside its armed phases. Arbitration does not add CDP
  response-stage support.
- No new blocked event type is introduced (M64 pump rule:
  `batch_has_blocked_event` + deferred-flush-first ordering —
  satisfied trivially; the builder verifies no new blocked event
  is added).

## §1. Design (mandated)

### D1 — A shared, match-aware arbitration registry in the actor

New in `crates/veyra-devtools/src/actor.rs`, next to
`interception_enabled`: a registry of pause matchers,
`Arc<Mutex<…>>` cloned from the actor (both servers already
hold the actor; no new crate, no `CombinedServer` change,
single-protocol servers get it for free — R4 is fixed in
BiDi-only mode too).

- Each armed session registers ONE matcher per target:
  `Arc<dyn Fn(&PauseQuery) -> bool + Send + Sync>` where
  `PauseQuery = { target_id, phase: Request|Response|Auth,
  url }`. The registry holds them keyed by (target, side,
  session); `register` returns a handle, `unregister` drops it.
- **The invariant (the whole milestone stands on it): the
  registered matcher MUST be the arm's own match predicate —
  the same function, not a re-implementation.** CDP: reuse
  `Session::fetch_matches(&url)` (`server.rs:1202`) for the
  request phase, and the `fetch_handle_auth` flag (target-wide,
  NOT URL-filtered — M146 §1) for the auth phase. BiDi: reuse
  `matching_intercept_ids` / `matching_intercept_ids_for_phase`
  (`dispatch.rs:447` / `:405`) — the closure captures the
  session's intercepts and answers "would MY session emit for
  this pause?". If the matcher and the arm ever disagree, the
  arbitration is wrong by construction; the gate pins the
  agreement (checks 1–7, 9).
- The registry answers one question: `would_emit(target, phase,
  url)` — true iff ANY registered matcher (either side) matches.
  Each auto-continue site consults it.

### D2 — The auto-continue rule (all six sites)

Auto-continue ONLY when (own match is empty) AND
(`would_emit(target, phase, url)` is false). In words: a side
that would not emit for this pause still waits if the other
side would.

- A1 (CDP response): auto-continue iff no BiDi response-phase
  matcher matches. CDP never registers a response matcher.
- A2 (CDP auth): auto-continue iff `!is_auth_enabled(target)`
  (existing M146 condition, unchanged) AND no BiDi auth-phase
  matcher matches.
- B1/B2/B3 (BiDi): auto-continue iff own match is empty AND
  `would_emit` is false (covers the CDP side AND other BiDi
  sessions — R4).
- CDP `FetchPaused`: unchanged (never auto-continues).

**Deadlock proof obligation (builder writes it in eval §4,
parent checks it):** when NEITHER side would emit, at least
one side auto-continues. The proof rests on: (i) for
`FetchPaused`, the BiDi arm is the auto-continuer of last
resort (its rule fires exactly when `would_emit` is false);
(ii) for `ResponsePaused`, the CDP arm fires exactly when
`would_emit` is false; (iii) for `AuthPaused`, both arms fire
exactly when the other side would not emit — and CDP's
"would emit" is target-wide (flag), so a CDP-armed pause is
always emitted by CDP. The both-armed-but-non-matching case
(check 9) is the concrete deadlock guard: both sides armed,
neither matches the URL → `would_emit` false → the pause
resolves (BiDi/CDP auto-continue) instead of hanging the
engine. If the proof fails anywhere, the design is wrong —
do not ship a timeout hack.

### D3 — The first decision wins, and the loser is told

Wrap the decision sender so the FIRST send claims the pause:
new `PauseDecision` sender type (actor.rs; the engine side
keeps receiving on the same mpsc `Receiver` — no engine
change). `send` returns `true` iff this call claimed the
pause; a later send returns `false` WITHOUT sending.

- CDP `dispatch_fetch_action` (`:1494/:1526/:1545/:1591`) and
  BiDi's answer path (`dispatch.rs:5489`): on `false`, return
  an honest error instead of `{}` — CDP: `INVALID_PARAMS`,
  `"Interception {id} already resolved"`; BiDi:
  `invalid argument` with the same message. (A second answer
  from the SAME session already errors via `take_pending` /
  the removed pending entry; this closes the CROSS-session
  hole.)
- Auto-continue and drain sites keep `let _ =` — they report
  to no client, and a lost race there is not a lie.

### D4 — Registration discipline (M146 seven-sites rule, extended)

Every site that writes the interception refcount or the auth
refcount gets a matching registry register/unregister, riding
the SAME transitions:
- CDP: `Fetch.enable` (pattern AND flag transitions — a
  re-enable with different patterns re-registers),
  `Fetch.disable`, detach, disconnect drain, target destroy
  (named sessions AND `default_session`) — the M146 seven.
- BiDi: `network.addIntercept` (`dispatch.rs:199`),
  `network.removeIntercept` (`:202`), session disconnect /
  destroy — the `set_interception_enabled` sites
  (`:392/:479/:482/:5191`) are the audit's starting list;
  the builder enumerates the exact set in eval §0 and the
  parent verifies it.
- A matcher left registered after its session dies is a
  FUTURE hang (a later pause waits for a dead session), not
  just a leak: the detach/disconnect paths are the critical
  sites, and gate check 10 pins them (a second navigation
  after a mid-pause detach must resolve normally).

## §2. What ships

- Rust: `actor.rs` (registry + `PauseDecision` sender type),
  `server.rs` (CDP: register/unregister at the seven sites,
  A1/A2 rule, D3 in `dispatch_fetch_action`),
  `dispatch.rs` (BiDi: register/unregister at the intercept
  sites, B1/B2/B3 rule, D3 in the answer path). No engine
  change, no `CombinedServer` change, no new CDP methods
  (92/16), no new blocked event type.
- **New unit tests are MANDATORY** (M164 lesson: the plan
  mandates them, the battery delta is exactly the new test
  count): the registry in isolation (register / unregister /
  `would_emit` matrix incl. both-armed-non-matching → false,
  one-side-matches → true, unregister-after-detach → false)
  and the decision-once wrapper (first send true, second
  false, engine still receives exactly the first). Battery
  totals move by exactly the new test count; the TND failed
  set must stay identical to the canonical 47 (the new tests
  are stub-safe — no JS needed — or the +N is explained in
  eval §4.5, M164 precedent).
- Gate (new): `crates/veyra-bidi/tests/client/
  puppeteer-combined-pause-arbitration-bidi.mjs` — one
  `veyra both --cdp-port 0 --bidi-port 0` process (debug
  binary, ports parsed from stdout, never assumed), driven
  by Puppeteer BiDi + Playwright CDP (`context.newCDPSession
  (page)`, M148) + a second raw-WS BiDi connection. Local
  HTTP fixture in-script (M146 pattern): `/plain` (normal
  page), `/other` (decoy URL for check 9), `/basic` (Basic
  401 — reuse the M146 fixture shape; Digest NOT needed),
  `/img.png` (1px PNG subresource for the response phase).
  Summary JSON on stdout, per-check lines on stderr, exit
  0/1, all checks run even if an earlier one fails (M157
  gate-totality: every evaluate total, try/catch).
- Regressions 231 → **232** (the one new script joins the
  `puppeteer-*.mjs` glob). Raw 17/17, Gate 3 23/23 unchanged.

## §3. Gate — 10 checks (all against one `veyra both` process)

1. **Request, CDP armed only** (R2): CDP `Fetch.enable`
   patterns `["*://127.0.0.1:*​/plain*"]`, BiDi connected with
   NO intercept. Navigate `/plain`. CDP gets `requestPaused`,
   answers `continueRequest` with a URL override to
   `/plain?via=cdp`. Assert the page shows the override
   (proves the BiDi auto-continue did NOT pre-empt the CDP
   answer). Fails on M164.
2. **Request, BiDi armed only** (pin): BiDi `addIntercept`
   `beforeRequestSent` for `/plain`, CDP connected with Fetch
   NOT enabled. BiDi answers `continueRequest` with a URL
   override. Assert the override applies. Passes on M164
   (guard — CDP never auto-continues `FetchPaused`).
3. **Response, BiDi armed only** (R1): BiDi `addIntercept`
   `responseStarted` for `/img.png`, CDP connected. Page loads
   `/img.png`; BiDi gets blocked `responseStarted`, answers
   `continueResponse` with status 418. Assert the observed
   response status is 418 (via `Runtime.evaluate` reading
   `performance` or a second fetch of the same URL — the
   builder picks the observable that actually reads the
   overridden response). Fails on M164 (CDP auto-continue
   wins, real 200 stands).
4. **Auth, CDP armed only** (R3): CDP `Fetch.enable`
   `handleAuthRequests: true`, BiDi connected with NO
   intercept. Navigate `/basic`. CDP gets `authRequired`,
   answers `continueWithAuth` ProvideCredentials →
   200 + SECRET-MARKER, exactly ONE `authRequired`. Fails on
   M164 (BiDi auto-continue wins, 401 stands) — the M146 §8
   case, verbatim.
5. **Auth, BiDi armed only** (R3 mirror): BiDi `addIntercept`
   `authRequired` for `/basic`, CDP connected with NO auth
   flag. BiDi answers `continueWithAuth` provideCredentials
   → 200 + SECRET-MARKER. Fails on M164 (CDP auto-continue
   wins).
6. **Both armed, request phase** (D3): CDP patterns + BiDi
   intercept both match `/plain`. Both sides receive their
   blocked events; CDP answers `continueRequest` (override
   A), BiDi answers `continueRequest` (override B) —
   near-simultaneous. Assert exactly ONE override takes
   effect AND the loser's reply is an honest error
   (`INVALID_PARAMS` / `invalid argument`, "already
   resolved"), NOT `{}`. Fails on M164 (loser gets `{}`).
7. **Within-BiDi race** (R4): TWO BiDi connections on the
   same target; one adds an intercept for `/plain`, the other
   adds none. Navigate `/plain`. The armed one gets the
   blocked event and answers with a URL override. Assert the
   override applies. Fails on M164 (the unarmed connection's
   auto-continue wins).
8. **Neither armed** (fail-open pin): no intercept anywhere;
   navigate `/plain` → loads normally, no hang. Passes on
   M164.
9. **Both armed, neither matches** (deadlock guard): CDP
   patterns for `/other`, BiDi intercept for `/other`;
   navigate `/plain` → loads normally, NO hang, within the
   gate's timeout. Passes on M164 (both sides auto-continue
   today) — it guards the NEW code against deadlocking.
10. **Detach mid-pause** (backstop pin): BiDi intercept armed
    for `/plain`; navigate; when the blocked event arrives,
    DISCONNECT the BiDi client without answering. Assert the
    navigation resolves (fail-open drain). Then navigate
    `/plain` AGAIN on a fresh BiDi connection with no
    intercept → resolves normally (proves the dead session's
    matcher was unregistered). Passes on M164 (the drain
    exists) — it guards the new registry's unregister path.

## §4. Negative control (vs the M164 binary)

Run the gate against the saved M164 binary
(`~/workspace/m164-logs/veyra-debug-m164`,
`e6e21824ec9ebf311794a741c0c89ce6eab35cce506c8eaff8f395b9cd2bcd03`).
Expected: **4/10 passing {2, 8, 9, 10}** — checks 1, 3, 4, 5, 6, 7
fail (the races + the false `{}`). If the measured set differs,
the parent adjudicates in eval §7.2 (M163/M164 precedent: the
plan's expectation has been wrong before — what matters is that
every failing check fails FOR THE RACE, and every passing check
passes for a reason the builder can name).

## §5. Acceptance (builder-measured)

- Gate 10/10 on the M165 binary; negctl 4/10 as §4 (or
  adjudicated).
- M153 gate 44/44; M163 gate 13/13; M164 gate 16/16.
- Battery: totals move by exactly the new unit-test count;
  TND failed set identical to the canonical 47; fuzz
  2000/2000; M11 ✓✓.
- Regressions **232/232**; raw 17/17; Gate 3 23/23; jscompat
  80/0/0 + 80/0/0 + 6/6.
- Lib `veyra-js` 309/309 (or + new unit tests, counted).
- Matrix: check `docs/TEST_CAPABILITY_MATRIX.md` for a
  combined-mode pause-arbitration row — if absent, ADD one
  (matrix 189 → 190) with the gate as its evidence; if
  present, flip it to VERIFIED. Either way the md/json agree.
- CDP 92/16 unchanged.
- Eval doc `docs/COMBINED_PAUSE_ARBITRATION_EVALUATION.md`
  §§0–6 complete; §7 untouched (parent's). The §4 deadlock
  proof is written out, not asserted.
- Brevity guard: all long output in `~/workspace/m165-logs/`;
  the report-back to the parent is ONE concise message (shas,
  per-suite tallies, defects — nothing else).

## §6. Out of scope (explicit)

- CDP response-stage support (CDP never answers response
  pauses — arbitration only stops it pre-empting BiDi).
- `javascript:` URLs, proxy/407 auth, `ResponsePaused`
  `continueWithAuth` (phase rule already rejects it).
- Changing the engine hook, the `interception_enabled`
  refcount, or the M146 `auth_enabled` refcount.
- Any new blocked event type; any change to `veyra both`
  startup, shutdown, or tab sharing.
- document.write Tier 2 (separate follow-up, El picks later).
