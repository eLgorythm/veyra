# M117 Evaluation — Session-scoped preload storage (owner-tag + prune)

## §0. Summary

**Verdict: DONE — option (a) shipped.** Preload scripts are now
owned: a BiDi session's scripts are tagged with its session id
and pruned when the session ends (`session.end` or connection
close); CDP scripts stay engine-global and untouched. A session
cannot remove another session's script — the rejection is
indistinguishable from an unknown id (`no such script`), so one
session cannot probe another's scripts.

What shipped: `InitScriptOwner` (`Global | Session(id)`) on
`InitScript`; the session id threaded into
`script.addPreloadScript` / `script.removePreloadScript`;
`session_end` (now async) and the connection-close path prune
via a new engine method; a new Gate 1
(`raw-session-preload-bidi.mjs`, 6/6 exit 0) kept as a permanent
regression; 2 new engine tests (`init_scripts.rs` 14 → 16).
`run_scripts` is UNCHANGED — no session filtering at run time.

The remaining deviation (plan §4) is real and observed, not
assumed: while session A is still alive, A's script DOES run on
a tab session B navigates (gate INFO line: B tab title `"ta"`).
Closing that needs option (b) — the session id threaded through
navigation — which the §2 check found no real driver for (see
§2).

## §1. What the plan asked for

Plan `docs/M117_PLAN.md` (from audit notes
`~/workspace/m113-logs-v/m117-audit-notes.md`, from M108 eval
§5):

1. Check first (§2): can one server have two live BiDi
   sessions, and does any real driver use two at once? Record
   with code evidence; option (a) is the honest scope if no.
2. Build option (a): owner-tag on `InitScript`; thread the
   session id into `script_add_preload_script`; prune on
   `session_end` + connection close via
   `engine.remove_init_scripts_of_session(id)`; cross-session
   `removePreloadScript` → rejection; `run_scripts` unchanged;
   CDP scripts unchanged; M115 registration order untouched.
3. Gates (§5): the 5-assertion raw-WS BiDi gate + engine
   tests for owner-tagging and cross-session removal rejection.
4. Do NOT build option (b) unless §2 finds a real
   two-live-sessions driver — then stop and re-plan.

## §2. The §2 check (done first, with code evidence)

**The server CAN have two live BiDi sessions.** `SessionStore`
(`crates/veyra-bidi/src/session.rs`) is a map of live sessions;
one WebSocket connection = one session (server.rs:4, 98–99);
`session.new` mints a tracked id (`dispatch.rs`, `session_new`),
`session.end` / connection close destroys it. Two WS
connections → two live sessions. The gate drives exactly that
(two raw-WS clients on one server), so the cross-session cases
are testable live — no sequential-session workaround was needed.

**No real driver uses two live sessions on one server.**
Puppeteer: `Session.from(connection, ...)` — the single
`session.new` call — is invoked exactly once, in
`Browser.create` (`puppeteer-core/lib/puppeteer/bidi/Browser.js:140`);
`new Session` appears nowhere else in the BiDi tree. One
connection per browser, one session per connection; two
Puppeteer instances are two `veyra bidi` processes (two
servers, two engines), not two sessions on one server.
Playwright cannot attach to a BiDi endpoint at all in 1.65.0
(the recorded gap). So option (b) has no consumer — option (a)
is the honest scope, and the simultaneous-sessions edge stays
a recorded deviation (§4), not a build.

## §3. What was built

### §3.1 Engine (`crates/veyra-engine-api/src/lib.rs`)

- `InitScriptOwner` (new, `#[derive(Debug, Clone, PartialEq, Eq)]`):
  `Global` (CDP scripts, engine-global) or `Session(String)`
  (a BiDi session's script; the String is the session id).
- `InitScript` gains `owner: InitScriptOwner`. The owner
  decides the script's LIFETIME (pruned at session end) and
  who may remove it via `removePreloadScript`; it does not
  affect run-time filtering (`run_scripts` untouched).
- `Engine::add_init_script` gains a 5th parameter `owner:
  InitScriptOwner`.
- `Engine::remove_init_script_for_owner(&mut self, id, owner)
  -> bool` (new): removes only when the owner matches.
- `Engine::remove_init_scripts_of_session(&mut self, session_id)
  -> usize` (new): prunes every script owned by one session,
  returns how many were removed; `Global` scripts untouched.
- `Engine::remove_init_script` (the CDP path) is unchanged and
  owner-blind on purpose: CDP has no session concept, so it
  removes by id alone.

### §3.2 Actor (`crates/veyra-devtools/src/actor.rs`)

- `EngineCommand::AddInitScript` gains `owner: InitScriptOwner`.
- Two new variants: `RemoveInitScriptOwned { identifier, owner,
  reply: Sender<bool> }` and `RemoveInitScriptsOfSession {
  session_id, reply: Sender<usize> }`, with matching
  `EngineActor` methods and handler arms.
- The BiDi server reuses this actor verbatim
  (`veyra-bidi/src/server.rs:62,97`), so both servers get the
  new commands with no BiDi-side actor code.

### §3.3 BiDi dispatch (`crates/veyra-bidi/src/dispatch.rs`)

- The session id is threaded into `script_add_preload_script`
  and `script_remove_preload_script` (call sites ~216): both
  take `session: &Option<String>`, the same shape other
  dispatch fns use.
- `addPreloadScript` tags the script `Session(id)`. A `None`
  session returns `invalid_session_id` — unreachable in
  practice, because `dispatch` already gates every method
  except `session.new` / `session.status` on a live session
  (`dispatch.rs:82–86`); the check matches `session_subscribe`
  and keeps the fn honest on its own.
- `removePreloadScript` removes via `remove_init_script_owned`
  with the caller's session as owner.
- `session_end` is now async: after the M60 fail-open
  (resolve intercepts, `sessions.end`), it awaits
  `actor.remove_init_scripts_of_session(id)`. Its only caller
  is the `dispatch` match arm (updated to `.await`); the two
  `dispatch` unit tests call it via `dispatch`, unchanged.
- Connection-close path (`server.rs:570`): after
  `sessions.end(&id)`, awaits the same prune — so a client
  that disconnects without `session.end` still loses its
  scripts.

### §3.4 CDP (`crates/veyra-devtools/src/server.rs:3742`)

- `Page.addScriptToEvaluateOnNewDocument` passes
  `InitScriptOwner::Global`. `removeScriptToEvaluateOnNewDocument`
  still uses the owner-blind `remove_init_script` — unchanged.
  Note (not a deviation, a scope line): CDP can still remove a
  BiDi session's script by id, because CDP has no session to
  check against. Nothing in the plan asked to change that, and
  changing it would break the CDP contract (remove by id).

## §4. Gates

### §4.1 Gate 1 — BiDi, raw-WS: `raw-session-preload-bidi.mjs`, 6/6 exit 0

Log: `~/workspace/m117-logs/gate1-bidi.log`. Two raw-WS clients
(A and B) on one server, plus a third (C) for the abrupt-close
case and a spawned CDP server for (5).

1. (prune-on-end) A adds a script (`document.title += 'a'`);
   A ends (`session.end` + connection close); B navigates a
   fresh tab → title `'t'`. PASS.
2. (prune-on-close) C adds a script (`title += 'c'`), then
   disconnects WITHOUT `session.end`; B navigates a fresh tab
   → title `'t'`. PASS.
3. (cross-remove) B calls `removePreloadScript` on A's script
   id while A is alive → `no such script`. PASS.
4. (own-remove) A adds a second script (`title += 'b'`),
   removes it → success; A navigates → title `'ta'` (first
   script ran, second did not). PASS.
5. (cdp-untouched) A CDP script (`Page.addScriptToEvaluateOnNewDocument`,
   `title += 'c'`) runs on a CDP-driven tab (`'tc'`), and still
   runs after A ends AND after B ends (`'tc'` again on
   re-navigation). PASS.
6. (order-kept) B's two scripts run in registration order
   (title `'tab'`). PASS — M115 order untouched by the owner tag.

INFO (not gated, printed): while A is alive, B's tab reads
title `"ta"` — A's script runs on B's tab. That is the §4
deviation, observed live. It is logged, not asserted, so a
future option-(b) implementation is not locked out by this gate.

The gate is kept as a permanent regression: registered in
`run-raw.sh` (raw 11 → 12). It pins the lazy shape of session
ownership — a future option-(b) attempt must move the INFO
line into an assertion deliberately.

### §4.2 Engine unit tests

`crates/veyra-engine-api/tests/init_scripts.rs`, 14 → **16**:

- `session_owned_scripts_pruned_on_session_end` — a
  BiDi-owned script (sess-a), another session's script
  (sess-b), and a Global script coexist; pruning sess-a
  removes exactly 1; the other two still resolve by id;
  pruning an unknown session removes 0.
- `remove_init_script_for_owner_rejects_other_owner` — a
  wrong owner answers exactly like an unknown id (`false`);
  a Global script is not removable via the owned path;
  the owning session removes its own script; the Global
  script is still there for the owner-blind path afterwards.

All 23 pre-existing `add_init_script` call sites in the file
were updated to pass `InitScriptOwner::Global` (mechanical;
one double-comma from the patch script caught and fixed before
building). Full file: **16/16** pass.

### §4.3 What the gate does NOT cover

- Two Puppeteer sessions on one server: impossible (see §2),
  so there is no Puppeteer-side gate — raw WS is the only
  shape that can drive two sessions, and it does.
- The simultaneous-sessions run-time edge (§4 deviation): no
  gate asserts it either way; the INFO line observes it.

## §5. Verification tallies (builder runs; parent verifies independently)

Builds debug + release: exit 0 (logs `build-debug.log`,
`build-release.log`); warnings = the same 3 pre-existing
(`bindings.rs:884/905`, `observer.rs:215`).

- Battery: default **1544/0**, realtext **1564/0**, nodefault
  **1544/0**, stub **52/0**, TND **73/47**, fuzz **2000/2000**
  (slowest 12,221 µs #1806), M11 ✓✓, cross-check **4777/47**.
  Deltas vs M116 are exactly +2/+2/+2 = the 2 new engine
  tests. No flakes in any phase this run.
- Regressions: **132/132 as-run** (unchanged count — the new
  gate is a raw run, not in the regression glob; no Wikipedia
  flake this run).
- Raw **12/12** (was 11/11 — the new gate is registered in
  `run-raw.sh`), Gate 3 **23/23**, probes **11/11 both drivers**
  (inside the regression glob), old probe **3/3 as-run**
  (example 978 ms, hackernews 1,056 ms, wikipedia 8,440 ms,
  innerText 109,512, textContent 146,729).
- Suite: regressions 132 (unchanged), raw 11 → **12**;
  engine tests 1544 (+2).

## §6. Follow-ups (named, not authorized — the rest of the chain)

- M115's cross-session-order deviation is only PARTLY closed:
  the leak-after-session-end half is closed (scripts die with
  their session); the simultaneous-sessions half (order across
  two live sessions, and A's scripts running on B's tabs while
  A is alive) needs option (b) — full per-session storage with
  the session id threaded through navigation. No real driver
  needs it today (§2); re-open only if one appears.
- Module identity, onload unification, worker realms, sync
  delivery, combined CDP+BiDi server (the rest of the chain).
- CDP `removeScriptToEvaluateOnNewDocument` removing a BiDi
  session's script by id (§3.4 note): out of scope, recorded.
- Chrome cross-world order probe (M115 §2.2/§6): still open,
  unrelated to this milestone.

## §7. [PARENT — verified 2026-11-22 ~03:35 WIB]

**Verdict: DONE, verified independently. Option (a) is the honest
scope; the §2 check holds.**

### §7.1 §2 check — verified from the sources

- `Session.from(connection, ...)` is invoked exactly once in the
  Puppeteer BiDi tree, at `Browser.js:140` (`Browser.create`);
  the only other `new Session` is inside `Session.js:73` — i.e.
  inside `Session.from` itself. Two Puppeteer instances are
  two `veyra bidi` processes (two servers, two engines), never
  two sessions on one server. Playwright cannot attach to a
  BiDi endpoint in 1.65.0 (the recorded gap). The builder's
  claim stands: option (b) has no consumer today.
- The server CAN have two live sessions (`SessionStore`, one
  per WS connection) — the gate drives exactly that, two raw-WS
  clients on one server, so the cross-session cases are tested
  live, not simulated.

### §7.2 Code audit — the mechanism is as claimed

- `InitScriptOwner` (`Global | Session(id)`) at
  `crates/veyra-engine-api/src/lib.rs:525`; `owner` field on
  `InitScript` (:546); `add_init_script` takes the owner as
  5th parameter (:2970); `remove_init_script_for_owner` (:3007)
  and `remove_init_scripts_of_session` (:3023) exist as
  described. `remove_init_script` (CDP path) is unchanged and
  owner-blind — confirmed by read.
- Actor: `RemoveInitScriptOwned` / `RemoveInitScriptsOfSession`
  variants with handler arms at `actor.rs:2645/2651` and the
  `remove_init_scripts_of_session` method at :1607. The BiDi
  server reuses this actor verbatim, so both servers get the
  new commands.
- Dispatch: `session_end` is async (:321) and awaits the prune
  (:329); the connection-close path prunes too (`server.rs:576`).
  Both `script_add_preload_script` and
  `script_remove_preload_script` take `session: &Option<String>`.
- Gate: `raw-session-preload-bidi.mjs` — all 6 assertions
  present (prune-on-end, prune-on-close, cross-remove,
  own-remove, cdp-untouched, order-kept), registered in
  `run-raw.sh` (raw 11 → 12). The while-A-alive INFO line is
  at :196–200, printed not asserted, exactly as the eval says.
- The cross-session error is `no such script` (`dispatch.rs:2773`,
  comment at :2752) — the same error an unknown id gets, and
  the M108-era test at :5446 pins exactly that. The plan's
  literal `no such preload script` was NOT shipped; the
  deviation is deliberate and correct: a distinct error would
  let one session probe another's script ids, which is the
  leak this milestone exists to close.

### §7.3 Parent tallies — identical to the builder's

- Builds debug + release: exit 0; warnings = the same 3
  pre-existing (`bindings.rs:884/905`, `observer.rs:215`).
- Gate `raw-session-preload-bidi.mjs`: **6/6 exit 0** on the
  parent's own run. The §4 deviation REPRODUCED live by the
  parent: INFO line reads B tab title `"ta"` while A is alive.
- Engine tests `init_scripts.rs`: **16/16** (0.60 s).
- Battery: default **1544/0**, realtext **1564/0**, nodefault
  **1544/0**, stub **52/0**, TND **73/47**, fuzz **2000/2000**
  (slowest 9,483 µs #0), M11 ✓✓ (both hash tests
  `m11_style_hashes_unchanged` /
  `m11_geometry_hashes_unchanged` ok), cross-check **4777/47**.
  Deltas vs M116 are exactly +2/+2/+2 = the 2 new engine
  tests. No flakes in any phase.
- Regressions: **132/132 as-run** (probes 11/11 both drivers
  inside the glob). Process note: the parent's first
  regressions run was killed by a VM restart at 0 bytes of
  output (no `REGRESSIONS:` line, no process left running);
  re-run from scratch, tallies are from the complete re-run
  only.
- Raw **12/12**, Gate 3 **23/23**, old probe **3/3 as-run**
  (example 868 ms, hackernews 751 ms, wikipedia 8,888 ms,
  innerText 109,512, textContent 146,731).
- Suite: raw 11 → **12**; engine tests 1544 (+2).

### §7.4 Deviations — all accepted

1. **Simultaneous-sessions run-time edge (plan §4, eval §4).**
   While A is alive, A's script runs on B's tab — observed
   live by the builder AND the parent (INFO `"ta"`). M115's
   cross-session-order deviation is therefore only HALF closed:
   the leak-after-session-end half is closed, the live-live
   half needs option (b). No real driver needs it (§7.1);
   re-open only if one appears. The gate deliberately does
   NOT assert the INFO line, so a future option-(b) build is
   not locked out.
2. **Error text `no such script`, not the plan's literal
   `no such preload script`.** Accepted — see §7.2: the
   indistinguishability from an unknown id is the point, and
   it is pinned by an existing test.
3. **CDP `removeScriptToEvaluateOnNewDocument` can still
   remove a BiDi session's script by id** (eval §3.4). Out of
   scope, recorded; changing it would break the CDP contract.

### §7.5 Process notes

- The builder followed the M116 lesson: its logs live in
  `~/workspace/m117-logs/`, never in the parent's `-v` dir.
  The parent copied all four drivers, updated `L=` in EVERY
  one to `~/workspace/m117-logs-v`, and diffed all four —
  the only diff is the `L=` line.
- Builder logs: `~/workspace/m117-logs/`; parent logs:
  `~/workspace/m117-logs-v/`.
