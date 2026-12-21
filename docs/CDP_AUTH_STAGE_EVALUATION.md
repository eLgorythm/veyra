# M146 Evaluation — CDP auth stage (`Fetch.authRequired` + `Fetch.continueWithAuth`)

## §0. Summary

M146 ships the CDP auth stage: a CDP client that enables
`Fetch` with `handleAuthRequests: true` now receives
`Fetch.authRequired` on a 401 carrying `WWW-Authenticate`, and
`Fetch.continueWithAuth` supplies credentials that the engine
retries with (Digest first, Basic second — M64/M68, unchanged).
Playwright's `setHTTPCredentials` works over CDP end to end, and
the raw-CDP shape matches the live protocol text.

Gate **8/8** on the fixed tree; negative control **2/8 pass
exactly {1, 5}** on the preserved M145 binary. Battery
**1707/1727/1707/66**, TND 73/47, fuzz 2000/2000, M11 ✓✓,
cross-check 5280/47. Regressions **173/174 as-run → effective
174/174** (Wikipedia flake, proven). Raw 16/16, Gate 3 23/23, jscompat 78/0/0
both, probes modern 11/11 both, old effective 3/3.

The headline finding of this milestone is a real bug the plan
did not foresee: a **per-connection fail-open in the `AuthPaused`
arm raced the answering session on another connection** and made
check 2 fail 7/8 on the first fixed build. It was diagnosed with
a dedicated diagnostic script, fixed with a cross-connection auth
refcount, and the gate then went 8/8. The fix is CDP-server-only;
zero engine change, zero BiDi change, zero actor change (§5.3).

## §1. What shipped

One source file changed: `crates/veyra-devtools/src/server.rs`
(CDP server only). One new gate script:
`crates/veyra-devtools/tests/client/playwright-network-auth.mjs`
(8 checks, §4 of the plan).

- `Session.fetch_handle_auth: bool` (server.rs:1113, default
  `false` at :1144); `Fetch.enable` reads `handleAuthRequests`
  as a bool and stores it.
- `Fetch.continueWithAuth` arm in `dispatch_fetch_action`:
  `ProvideCredentials` → `ContinueWithAuth { Some((u, p)) }`
  (missing username/password → `INVALID_PARAMS`);
  `Default` / `CancelAuth` → `ContinueWithAuth { None }`;
  unknown `response` value → `INVALID_PARAMS`. Looked up via
  the existing `take_pending` (unknown id → `INVALID_PARAMS,
  "No interception with id …"`). Added to the normal dispatch
  match AND to the inline path in `await_with_live_events` (the
  inline arm is required — without it the answer deadlocks
  mid-navigation).
- `Fetch.disable` clears the flag (and drops the auth refcount,
  §5.3).
- `AuthPaused` arm (server.rs:5682–5790) emits
  `Fetch.authRequired` to sessions on the target with the flag
  set (named sessions + default_session, mirroring the
  `FetchPaused` arm), recording `decision_tx` in each receiving
  session's `pending_interceptions` under the interception id.
  Event params: `requestId` = the auth consult's interception id,
  `request` {url, method, headers}, `frameId` from
  `ServerState::frame_id`, `resourceType`, `authChallenge`
  {source `"Server"`, origin via
  `veyra_core::parse_url(…).serialize_origin()`, scheme/realm =
  FIRST challenge in engine order}. No `response` field (live
  protocol text has none — §2).
- `ServerState::auth_enabled: Mutex<HashMap<u64, usize>>`
  (server.rs:118) + `set_auth_enabled` / `is_auth_enabled`
  (:139–:163): a refcount of CDP sessions with auth armed per
  target, mirroring the actor's `interception_enabled` refcount.
  Written at all seven interception-refcount sites
  (`Fetch.enable` flag transitions, `Fetch.disable`, detach,
  disconnect drain, target destroy — named sessions and
  default_session). The `AuthPaused` arm's fail-open consults
  it (§5.3).

## §2. Protocol facts (live text, read BEFORE code)

Tip-of-tree `browser_protocol.json`, crawled 2026-11-28 12:16
UTC. **Plan premise corrected from live text before code:**
`Fetch.authRequired` has **NO `response` field** — params are
`{requestId, request, frameId, resourceType, authChallenge}`.
The plan's first draft listed a `response` field; plan §2.1,
§2.3, §3.1 and §4 check 2 were corrected on the record before
the gate was written. `AuthChallenge` =
`{source?: Server|Proxy, origin, scheme, realm}`;
`AuthChallengeResponse` =
`{response: Default|CancelAuth|ProvideCredentials, username?,
password?}`; `continueWithAuth` =
`{requestId, authChallengeResponse}`. `Fetch.enable`: `patterns`
optional ("If not set, all requests will be affected"),
`handleAuthRequests` optional bool. The gate asserts the
absence of `response` (check 2).

## §3. Gate — repro-first

`playwright-network-auth.mjs`, 8 checks per plan §4 (fixture
mirrors the BiDi gate: `/basic`, `/basic-digest`,
`/basic-img`, `/basic-js`, `/app.js`, per-route `hits`).

- **Repro on the unfixed tree: 2/8 pass, exactly {1, 5}** —
  matches the CORRECTED negctl expectation (plan §4.1 as
  corrected by the builder before the run; the first draft's
  3/8 {1, 4, 5} was wrong — check 4 asserts "exactly ONE
  `authRequired`", which cannot pass where the observer counts
  0). Log: `~/workspace/m146-logs/gate-prefixed.log`.
- **Fixed tree, first build: 7/8** — check 2 failed
  (`events=1 status=401`): the event arrived with the right
  shape, but the engine resumed with the 401. Root cause §5.3.
- **Fixed tree, after the §5.3 fix: 8/8** (exit 0). Log:
  `~/workspace/m146-logs/gate-fixed.log`.

Gate-design correction (from the repro run, already in plan
§4): the plan's first draft used `context.newCDPSession(page)`
for the raw phases. That FAILS on Veyra — Playwright
implements it via `Target.attachToBrowserTarget`, which Veyra
does NOT implement (known gap, follow-ups §8). The gate instead
opens a raw WebSocket to the page target's
`webSocketDebuggerUrl` from `GET /json/list` (the established
`cdp-contexts.mjs` pattern; `ws` loaded from the BiDi client's
node_modules via `createRequire`). The page is first stamped to
a `/blank` marker route so the target can be found by URL. No
milestone-semantics change.

## §4. Negative control

Gate run against the preserved M145 binary
(`~/workspace/m145-logs-v/fixed-bin/veyra-debug`, sha256
`2f36741a…`, swapped into `target/debug/veyra` for the run,
fixed binary restored after and re-verified by sha256):
**2/8 pass, exactly {1, 5}**, failing exactly {2, 3, 4, 6, 7, 8}
— matches the corrected §4.1 expectation. Log:
`~/workspace/m146-logs/gate-negctl.log`. Check 2 on the old
tree: `events=0 status=401 ev=null` (no event ever arrives);
check 6: page 200 but subresources unauthenticated
(`img=[true,0]`); check 7: Digest 401, hits=1.

## §5. Deviations from the plan

### §5.1 Live-protocol correction (§2)

`Fetch.authRequired` has no `response` field. Plan corrected
on the record before code. Good outcome, not a failure
(M139/M140/M142 precedent).

### §5.2 Gate-design + negctl corrections (in the plan already)

Raw-WS phases instead of `newCDPSession` (§3 above); negctl
expectation corrected 3/8 {1, 4, 5} → 2/8 {1, 5} (§4 above).
Both corrected by the builder BEFORE the runs they affect,
and both are already written into plan §4/§4.1.

### §5.3 THE check-2 race — per-connection fail-open vs the global auth refcount (NOT in the plan)

The first fixed build went 7/8: check 2's `authRequired`
arrived with the right shape and `continueWithAuth` returned
`{}`, but the navigation resolved 401 with no retry fetch
(hits `/basic` = 1). Diagnosis (diagnostic script
`/tmp/m146-diag.mjs`, run from a copy in the client dir, deleted
after — full flow logged): the decision reached the server but
the engine had ALREADY resumed with the 401.

Root cause: the `AuthPaused` arm's fail-open was
per-connection — `if !emitted { send cont() }`. The pause is
broadcast to EVERY connection. In check 2 there are two
connections: Playwright's (no `fetch_handle_auth`) and the raw
WS (flag set). Playwright's connection ran the arm first, saw
no matching session on ITS list, and auto-continued the pause
immediately — the first decision wins, so the raw session's
later `ContinueWithAuth` was sent to a consumed channel
(silently dropped; the client still got `{}`). The pre-M146
code had the same unconditional fail-open, but it was harmless
then: nobody ever answered an auth pause, so the first
`cont()` was also the only answer.

Fix (server.rs only, no actor/BiDi/engine change):
`ServerState::auth_enabled`, a refcount of CDP sessions with
auth armed per target, written at all seven
interception-refcount sites and following the FLAG's
transitions in `Fetch.enable` (a session can re-enable with a
different flag value). The arm now auto-continues ONLY when
`!emitted && !is_auth_enabled(target_id)` — i.e. no CDP
session ANYWHERE has auth armed on this target (the pre-M146
behavior, preserved exactly). When auth is armed somewhere,
a connection without a matching session does nothing; the
armed session's connection emits and its client answers. If
the armed session detaches mid-pause, its detach path drains
its pending table to Continue — the backstop. The alternative
considered (gating the send in the actor's hook closure) was
rejected: the actor's interception refcount is shared with
the BiDi server, which also calls `set_interception_enabled`
and receives `AuthPaused` — an actor-side gate keyed on a
CDP-only refcount would have starved BiDi auth in a BiDi-only
process. Keeping the check in the CDP server leaves BiDi
behavior exactly as it was.

Check 4 exercises the intended two-session shape: Playwright
and the raw observer BOTH hold the flag, both receive the
event, Playwright's answer wins the race, the observer only
counts. It passes.

### §5.4 Compile fixes (two, both mine)

1. `parse_url(url)` → `parse_url(url.as_str())` — E0308, the
   `AuthPaused` arm's `url` is a `String`. First build failed
   debug + release exit 101 on this alone.
2. `Fetch.disable` E0502: the auth-refcount drop was written
   inside the `session_mut` borrow before the last use of
   `session`; restructured to `let was_auth = …` before the
   flag clear, refcount drop after (same shape as the existing
   interception drop). Second build failed exit 101 on this
   alone; third build green.

### §5.5 Plan §6 hash typo (parent to adjudicate)

Plan §6 says "Restore the fixed binary byte-identical (`cmp` +
sha256 `2f36741a…`)". `2f36741a…` is the M145 binary's hash,
not the fixed one. The fixed binary was restored by copying
the preserved copy back and verifying sha256 `6bb29e84…`
(matches the preserved copy); `cmp` was not run — sha256 of
the restored file is the byte-identity check used.

## §6. Verification tallies (builder)

- Builds: debug + release exit 0, exactly the 3 pre-existing
  warnings (`veyra-js` lib, `variable does not need to be
  mutable`). Logs: `build-debug2.log`, `build-release2.log`
  (the `build-debug.log` / `build-release.log` pair is the
  failed first build, E0308; the `build-debug2` /
  `build-release2` pair is the green build after §5.4).
- Fixed binary preserved at
  `~/workspace/m146-logs/fixed-bin/veyra-debug`, sha256
  `6bb29e8488138624b383aad5449ef79645269237d75240adafad2b6846641205`.
- Gate: 8/8 fixed tree; negctl 2/8 {1, 5} on the M145 binary
  (§4).
- Engine tests (smoke, no engine change, no new engine
  tests): `veyra-net --lib net_tests` **41/0**.
  Log: `~/workspace/m146-logs/engine-net-tests.log`.
- Battery (12:31–12:46 UTC, ~15 min): default **1707/0**,
  realtext **1727/0**, nodefault **1707/0**, stub **66/0**,
  true-nodefault **73/47** (failed set identical to M145 —
  the baseline js-dependent failures), fuzz **2000/2000, 0
  panics** (slowest 16,456 µs #0), M11 style + geometry hash
  tests ✓✓. Cross-check **5280/47**. Delta vs M145:
  **+0/+0/+0/+0** (nodefault is 1707/0 clean this time vs the
  parent's M145 as-run 1706/1 flake — the flake, not a real
  delta). Logs: `~/workspace/m146-logs/battery-*.log`,
  `fuzz.log`, `battery-progress.txt`.
- Regressions: **173/174 as-run → effective 174/174** — the one
  failure is `playwright-wikipedia.mjs`, the known Wikipedia
  gate flake (DEBUG binary, 10 s timeout): `page.goto: Timeout
  10000ms exceeded` on `waitUntil: 'load'`. Release proof
  (copy in the client dir, `TIMEOUT` 10_000 → 30_000 +
  `VEYRA_BIN` = release binary, diff-verified 1 line, copy
  deleted after): **{"ok":true,"ms":10104,"title":"Internet -
  Wikipedia","bodyChars":146812}** — the goto took 10,104 ms,
  104 ms over the limit. Log:
  `~/workspace/m146-logs/wiki-proof2.log`. The BiDi auth gate
  (`puppeteer-network-auth-bidi.mjs`) is green inside
  regressions (`ALL STEPS OK`). Driver:
  `~/workspace/m146-logs/run-regressions.sh`,
  `regressions-driver.log`, `reg-*.log`.
- **Binary-substitution note (builder-owned):** the first
  post-battery suite runs (regressions 174/174, raw 16/16,
  Gate 3 23/23, jscompat 78/0/0, probes) ran on a binary the
  battery's `cargo test` had rebuilt (`6d65bdec…`), NOT the
  preserved `cargo build` binary (`6bb29e84…`). A fresh
  `cargo build --offline` reproduces `6bb29e84…` exactly, so
  `cargo test` builds the bin target differently from `cargo
  build` (same source, different bytes). All four suites were
  therefore RE-RUN on the restored preserved binary (sha256
  verified `6bb29e84…` before and after the re-runs): the
  tallies above are the re-run numbers. The first-run numbers
  were identical except regressions (174/174 there — Wikipedia
  passed inside the old probe that time — vs 173/174 here with
  the driver-level flake, proven above). The battery itself
  (which does the rebuilding) and the gate (run before the
  battery) are unaffected.
- Raw: **16/16** (re-run on the preserved binary; first run
  on the test-profile rebuild was also 16/16). Log:
  `~/workspace/m146-logs/raw-driver.log`.
- Gate 3: **23/23** (6 CDP + 17 BiDi; re-run on the preserved
  binary, first run also 23/23). Log:
  `~/workspace/m146-logs/gate3-driver.log`.
- jscompat: **78/0/0 both** (BiDi + CDP; re-run on the
  preserved binary, first run also 78/0/0 both).
  Logs: `~/workspace/m146-logs/jscompat-bidi.log`,
  `jscompat-cdp.log`.
- Probes: modern **11/11 both** (all `firstFailure: null`,
  same in both runs);
  old probe **2/3 as-run → effective 3/3**: Wikipedia failed
  with a 10 s goto timeout on the DEBUG binary (the known
  flake). Release proof (copy in the client dir,
  `STEP_TIMEOUT` 10_000 → 30_000 + release binary,
  diff-verified 2 lines, copy deleted after):
  **goto 10,378 ms, firstFailure null, innerText 109,554,
  textContent 146,812** — baselines ~109k / ~146k. The modern
  probe's Wikipedia also passed in the same run, and the
  `playwright-wikipedia.mjs` proof (§6 regressions) passed at
  10,104 ms on the release binary. Log:
  `~/workspace/m146-logs/wiki-proof.log`.
- Suite drivers copied from `~/workspace/m145-logs-v/`,
  `L=` updated in ALL FOUR, diffed — only the `L=` line
  differs in each.

## §7. Parent verification (independent)

**Verdict: PASS.**

- Builds: debug + release exit 0, exactly the 3 pre-existing
  warnings, on the parent's own runs. The parent-built binary is
  byte-identical to the builder's preserved binary (sha256
  `6bb29e84…`, `cmp` clean after the negctl swap).
- Gate: **8/8** on the parent's own run (log
  `m146-logs-v/gate-network-auth-cdp.log`). Negative control on the
  preserved M145 binary (`2f36741a…`): **2/8 passing exactly
  {1, 5}**, failing {2, 3, 4, 6, 7, 8} — matches the CORRECTED
  expectation, not the plan's first draft.
- Engine smoke: `veyra-net --lib net_tests` **41/0** (parent).

### §7.1 Adjudications (owned)

1. **Negctl 3/8 → 2/8 (§5.2): the plan's §4.1 was wrong — the
   parent's error, not the gate's.** Check 4 asserts "exactly ONE
   `authRequired`"; on the old tree the observer counts 0, so it
   cannot pass. The builder corrected the expectation BEFORE the
   run; the repro-first run on the unfixed tree gave 2/8 {1, 5};
   the parent's own negctl confirms 2/8 {1, 5}. The gate is
   proven by the repro, not by adjusting an expectation to fit
   a run (M112 precedent).
2. **Live-protocol correction (§5.1): confirmed independently.**
   The parent read tip-of-tree `browser_protocol.json` itself
   (crawled 2026-11-28 13:35 UTC): `Fetch.authRequired` params
   are `{requestId, request, frameId, resourceType,
   authChallenge}` — **no `response` field**. The plan's first
   draft was wrong; correcting it from live text before code is
   the good outcome (M139/M140/M142 precedent). The gate asserts
   the absence (check 2).
3. **The check-2 race (§5.3): a real bug the plan did not
   foresee — the fix is verified in code, not just by the gate
   going green.** The parent read the arms: the `FetchPaused`
   arm NEVER auto-continues (no `cont()` in that arm at all),
   so the race was auth-specific — only the `AuthPaused` arm
   had the unconditional per-connection fail-open. The fix
   (`ServerState::auth_enabled`, auto-continue only when no CDP
   session anywhere has auth armed) is CDP-server-local: no
   actor, BiDi, or engine change; the refcount is written at
   all seven interception-refcount sites; `Fetch.enable`
   follows the FLAG's transitions (a re-enable with a different
   flag value moves the count); `Fetch.disable` clears it.
   First fixed build 7/8 → 8/8 after the fix. Accepted.
4. **Gate-design correction (§3): accepted.** Playwright
   implements `context.newCDPSession(page)` via
   `Target.attachToBrowserTarget`, which Veyra does not
   implement (known gap, §8). The raw-WS workaround (`GET
   /json/list` → `webSocketDebuggerUrl`, the established
   `cdp-contexts.mjs` pattern) is sound.
5. **Plan §6 hash typo (§5.5): the parent's error.** `2f36741a…`
   is the M145 binary, not the fixed one. The builder restored
   via `6bb29e84…`; the parent ran `cmp` — byte-identical.
   Owned.

### §7.2 Parent tallies (= builder's)

- Battery (re-run, parent): default **1707/0**, realtext
  **1725/2 as-run** — both failures are known flakes
  (`m12_probe_layouts_stay_out_of_phases`,
  `microbenchmark_split_sane`), each proven by an isolated
  re-run (m12 1/1, split 4/4) → **effective 1727/0**;
  nodefault **1707/0**, stub **66/0**, true-nodefault **73/47**
  (failed-name SET identical to M145 — the diff shows only
  two `test result:` summary lines differing in timing);
  fuzz **2000/2000, 0 panics** (slowest 16,456 µs #0); M11
  style + geometry ✓✓; cross-check **5280/47 effective**.
- Regressions: **174/174 as-run** (Wikipedia PASSED as-run,
  8,376 ms, bodyChars 146,828 — no release proof needed; the
  new auth gate 8/8 inside; the BiDi auth gate green inside).
- Raw **16/16**; Gate 3 **23/23**; jscompat **78/0/0 both**;
  probes modern **11/11 both** + old **3/3** (Wikipedia
  9,180 ms). Delta vs M145: **+0/+0/+0/+0** (no engine
  change; the new gate is client-side only).

### §7.3 Verification process note (owned)

The parent verification itself stalled ~8 hours: the battery
re-run finished 23:52 WIB 28 Nov, but the follow-up suites did
not start until El asked "Kok lama" at 07:46 WIB 29 Nov,
because the background reminders stopped after the restart
guard and the parent did not poll the logs on a timer
(`long_verification_watch` skill: poll the logs yourself, never
wait for a handoff signal). The regressions run pid 3273 also
died in a VM restart and was re-run to 174/174. No tally was
affected — every phase has a finished marker and the
regression count matches — but the delay was a process
failure, recorded here and in the alignment record.

### §7.4 Honest limits (from §8, endorsed)

- The combined-mode (`veyra both`) race: the BiDi server
  auto-continues an `AuthPaused` when no BiDi intercept
  matches, racing a CDP auth answer — an open design question,
  not fixed by M146 (the CDP-only process is fixed).
- Late answers get a false `{}` (`take_pending` +
  `let _ = tx.send(…)`); same as request pauses today.
- `ResponsePaused` auto-continue stays unconditional
  (pre-existing; CDP never answers response pauses).
- M145 §5.5/§8 watch items are unaffected.

## §8. Follow-ups and known limitations

- **Combined-mode (`veyra both`) race (pre-existing shape,
  NOT fixed by M146):** the BiDi server auto-continues an
  `AuthPaused` when no BiDi intercept matches
  (`dispatch.rs` — same rule as its `FetchPaused` /
  `ResponsePaused` handling). In `both` mode that
  auto-continue races a CDP auth answer the same way §5.3
  raced inside the CDP server — if only a CDP session has
  auth armed and no BiDi intercept matches, the BiDi side's
  immediate `cont()` can win and the CDP client's
  credentials are silently dropped. The CDP-only process
  (where the gate runs) is fixed by the refcount; the
  combined-mode arbitration between two servers answering
  the same pause is an open design question, same shape for
  request pauses. A future milestone that touches
  `both`-mode pause arbitration should cover it.
- **`Target.attachToBrowserTarget` still missing** (known
  gap): proven again by the gate-design correction —
  Playwright's `context.newCDPSession(page)` fails with
  `Method not found`. The raw-WS workaround stands.
- **CDP method count 81 → 82** (`Fetch.continueWithAuth`
  added). The re-baseline lands in the testing re-run that
  follows M146 (El's order, 2026-11-28 19:10 WIB).
- **Late answers get a false `{}`:** `take_pending` +
  `let _ = tx.send(…)` means a client that answers after
  the first decision was consumed gets a success reply for
  an answer that was dropped. Same as request pauses today;
  worth a look if a future client reports "I answered but
  nothing happened".
- **Maintenance note:** the auth refcount must be mirrored
  at every future site that drops the interception refcount —
  the seven sites are listed in §1. A new refcount-drop site
  that forgets auth leaks the count (arm never auto-continues
  for that target) or, worse, drops it early (arm
  auto-continues while a session is still armed). The
  `resolve_pending_to_continue` drain on detach/disconnect
  is the backstop against an engine-thread block in both
  directions.
- **`ResponsePaused` auto-continue is unconditional** in the
  CDP server (pre-existing; CDP never answers response
  pauses — BiDi-only). Untouched by M146.
- No engine change, so no M145 §5.5/§8 watch items are
  affected; the M123 retry guard and the interception-override
  end-to-end gate remain open as before.
