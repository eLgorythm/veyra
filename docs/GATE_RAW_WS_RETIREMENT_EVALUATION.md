# M150 Evaluation — Retire the raw-WebSocket phases in the M146/M147 gates

## §0. Summary

M150 retires the raw-WebSocket phases in **both** scripts in
scope — as a HYBRID for the timezone gate. `playwright-network-auth.mjs`
(M146) is rewritten to `context.newCDPSession(page)` and is
**equivalent and discriminating: 8/8 on the fixed tree, 2/8 on
the M145 binary with the same failing set as the original
gate's M146 negative control**. `playwright-timezone-cdp.mjs`
(M147) is rewritten the same way for its 12 observable
checks, while its 3 error checks keep a minimal raw-WebSocket
session — the parent's call, option (a) (§5.5): Playwright's
`CDPSession.send` drops the numeric protocol error code, so
only raw WS can assert `-32602`. The hybrid scores **15/15 on
the fixed tree and 2/15 on the M146 binary**, with the error
checks failing there as `-32601` (method absent) — the raw
path discriminates the code, it is not vacuous.

No engine change. No BiDi change. Binary stays the M148 preserved
one (`fe6300f4…` debug / `7f22f346…` release). Delta vs M149: +0/+0/+0/+0.

## §1. What shipped

### §1.1 `playwright-network-auth.mjs` — rewritten (the first of two repo changes; the second is §1.2)

- `connectRaw(port, pageUrl)` (raw WS via `GET /json/list` →
  `webSocketDebuggerUrl`, ~35 lines incl. the `ws` require) is
  replaced by `connectSession(ctx, page)`: `await
  ctx.newCDPSession(page)`, returning the same `{send, on, close}`
  shape so the eight checks below it are untouched —
  `send` → `session.send`, `on` → `session.on`, `close` →
  `session.detach()` (with rejections swallowed, §5.2).
- Check 2 uses `connectSession(ctx, page)`; check 4 uses a second
  session as observer-only, exactly as before. Internal renames
  only: `raw` → `session`, `raw4` → `session4`.
- Header comments updated (:6, :29–32, check-2/4 comments) to state
  the new mechanism and why it works now (M148's
  `Target.attachToBrowserTarget`; the root session is created lazily
  via `createBrowserSession`).
- ONE deliberate check-name change, name only, assertion untouched:
  check 2 was `'2 raw authRequired shape + 200 + one event'`, now
  `'2 authRequired shape + 200 + one event'` — the word "raw"
  described the retired transport. All 8 assertions, timeouts
  (10 s), and expected values are byte-identical otherwise (diff
  against `~/workspace/m150-logs/orig/` confirms: comments +
  adapter + renames + that one name).
- The `/blank` stamp gotos before session creation are KEPT — they
  are no longer needed for target lookup, but they reset page state
  after check (1)/(3), so removing them would change page state.

### §1.2 `playwright-timezone-cdp.mjs` — HYBRID (parent's call, option (a); see §5.5)

- The full-session rewrite was attempted first (`connectSession`
  adapter + stub fallback, §5.1) and run on the fixed tree:
  **12/15**, failing exactly the three error checks (§5.1).
  No assertion was relaxed, reworded, or dropped to make it
  pass. That attempt is preserved at
  `~/workspace/m150-logs/timezone-rewritten-attempt.mjs`.
- The shipped script is the HYBRID built from that attempt:
  the 12 non-error checks run over `context.newCDPSession(page)`
  exactly as in the attempt (including the stub fallback and
  the §5.2 `close()` fix), and the 3 error checks run over a
  minimal restored `connectRaw` (from
  `~/workspace/m150-logs/orig/`, byte-identical to the M147
  version) used for page A only — `rawB` is gone, nothing
  else uses raw WS. The header comment states why the raw
  path must stay (Playwright drops the numeric error code;
  only the raw client builds `Protocol error (<code>):
  <message>` from the JSON-RPC error object).
- The hybrid scores **15/15 on the fixed tree**
  (`gate-timezone-hybrid.log`) and **2/15 on the M146
  binary** (`negctl-timezone-hybrid-m146.log`, §3.2) — the
  error checks there fail as `Protocol error (-32601):
  Method not found`, i.e. the raw path observes the code
  and discriminates it; it is not vacuous.
- The other two M147 CDP gates were confirmed by reading to need
  nothing: `playwright-five-gaps-cdp.mjs` drives everything through
  `page.evaluate`, `playwright-windows1252-cdp.mjs` through
  `page.evaluate` + `page.goto` — no `newCDPSession` / `connectRaw`
  / `WebSocket` / `/json/list` anywhere in either. Both re-run
  unchanged: 48/48 and 6/6 (§6).

### §1.3 What the wire difference is (network-auth race, plan §4)

- Before: the answering session was a SEPARATE WebSocket
  connection to the page target; Playwright's connection
  auto-continued the broadcast auth pause before the raw session
  answered — the M146 headline bug, fixed by the cross-connection
  `ServerState::auth_enabled` refcount (keyed by target id,
  written only from sessions with `Some(target_id)`).
- After: the answering session lives on the SAME Playwright
  connection (a `newCDPSession` under the root session). The
  refcount still gates auto-continue because a page session HAS a
  target id — and check 2 passing 8/8 proves it empirically: the
  `Fetch.authRequired` event arrives on the session, the session
  answers with `ProvideCredentials`, and exactly ONE event is
  observed (no double-pause, no auto-continue racing the answer).
  Check 4 (observer session counts exactly 1 while Playwright
  answers) proves the same from the other side.

## §2. Protocol facts (live text, read BEFORE code)

- `context.newCDPSession(page)` needs the root session (M148
  §7.3): `_clientRootSession()` lazily creates it via
  `createBrowserSession()` → `Target.attachToBrowserTarget`. That
  is why the rewrite works now and could not work before M148.
- Playwright 1.65.0 (`coreBundle.js`, read by the builder):
  a protocol error response is rejected as
  `callback.error.setMessage(object.error.message)`, and
  `setMessage` rewrites to `` `Protocol error (${method}):
  ${message}` ``. The numeric `error.code` is NEVER copied onto
  the `ProtocolError` (its fields are `method` and `logs` only).
  So through ANY Playwright `CDPSession`, the observable rejection
  is `Protocol error (Emulation.setTimezoneOverride): <server
  message>` — the code `-32602` is unobservable.
- Veyra's server messages for the three timezone failures
  (`server.rs:4540–4549`, `veyra-core/src/timezone.rs:83–106`)
  contain no code: `"missing timezoneId"`, `"invalid timezone
  name: ..."`, `"cannot read timezone ...: ..."`. Hence the three
  checks' `err.includes('-32602')` cannot pass through a
  Playwright session on ANY tree — this is a transport property,
  not a Veyra bug and not a gate bug.

## §3. Gate — equivalence + discrimination

### §3.1 Equivalence (fixed tree, preserved binary `fe6300f4…`)

| script | original | rewritten |
|---|---|---|
| network-auth | **8/8** (`gate-network-auth-orig.log`) | **8/8** (`gate-network-auth-new.log`, re-run after the §5.2 adapter fix: 8/8, `gate-network-auth-new2.log`) |
| timezone | **15/15** (`gate-timezone-orig.log`) | **15/15 HYBRID** (`gate-timezone-hybrid.log`) — 12 session checks + 3 raw-WS error checks (§1.2, §5.5). The full-session attempt was 12/15 (`gate-timezone-new.log`), failing exactly {`tz-unknown-zone-errors`, `tz-traversal-errors`, `tz-missing-param-errors`} — §5.1 |

### §3.2 Negative control (rewritten scripts on pre-fix binaries)

**network-auth on the M145 binary (`2f36741a…`, pre-auth-stage):
2/8, passing exactly {1, 5}** — the SAME failing set as the
original gate's M146 negative control. Verbatim details:

| check | M145 binary |
|---|---|
| 1 control 401 loads | PASS |
| 2 authRequired shape + 200 + one event | FAIL — `browserContext.newCDPSession: Protocol error (Target.attachToBrowserTarget): Method not found` |
| 3 setHTTPCredentials 200 | FAIL — `status=401` |
| 4 wrong credentials 401 + one authRequired | FAIL — `browserContext.newCDPSession: Protocol error (Target.attachToBrowserTarget): Method not found` |
| 5 clear credentials 401 | PASS |
| 6 subresources load | FAIL — `status=200 t=none img=[true,0]` (auth JS never ran) |
| 7 Digest 200 | FAIL — `status=401` |
| 8 new page 200 | FAIL — `status=401` |

**timezone hybrid on the M146 binary (`6bb29e84…`,
pre-timezone-override): 2/15, passing exactly
{`tz-baseline-is-number`, `tz-clear-restores-baseline`}**
(`negctl-timezone-hybrid-m146.log`) — the same two vacuous
passes as the attempt's negctl. The 13 failures split
exactly along the hybrid's two transports: the 10
session-dependent checks fail with the stub's creation
error (`PROTOCOL-ERROR:browserContext.newCDPSession:
Protocol error (Target.attachToBrowserTarget): Method not
found`), and the 3 error checks fail as `Protocol error
(-32601): Method not found` — the raw path observes the
numeric code, and on this tree the code is -32601 (the
method does not exist yet), not -32602. The two passes are
vacuous in the same sense as the M147 negctl: they never
touch the session or the override (baseline is a
`page.evaluate`; clear-restores-baseline holds because
nothing was ever set). The attempt's own negctl (same
2/15, `negctl-timezone-m146.log`) is superseded by
this one.

**Conflation note (honest, read this before citing either
negctl):** both pre-fix binaries predate M148, so
`newCDPSession` itself does not exist on them. The rewritten
negctls therefore prove the gates need the fix PLUS M148 jointly,
not the fix alone. The fix-alone discrimination is established by
the combination: (a) equivalence with the original gate on the
fixed tree, (b) the original gate's own negative control
(network-auth 2/8 on M145 in M146; timezone 2/15 builder / 5/15
parent on M146 in M147), (c) the mechanism (check 2 asserts the
`authRequired` event + `continueWithAuth` → 200, which cannot
pass without the auth stage; the timezone checks assert the
override's observable effects).

## §4. Negative control — see §3.2 (tables above)

## §5. Deviations from the plan

### §5.1 BLOCKER — the timezone error checks cannot be expressed through a Playwright session

The three checks assert `err.includes('-32602')` on the rejection
from `Emulation.setTimezoneOverride` (unknown zone, path
traversal, missing param). Through a Playwright `CDPSession` the
rejection strings are, verbatim from the fixed-tree run:

- `Error: cdpSession.send: Protocol error (Emulation.setTimezoneOverride): cannot read timezone "Mars/Olympus": No such file or directory (os error 2)`
- `Error: cdpSession.send: Protocol error (Emulation.setTimezoneOverride): invalid timezone name: "America/New_York/../../etc/passwd"`
- `Error: cdpSession.send: Protocol error (Emulation.setTimezoneOverride): missing timezoneId`

No `-32602` anywhere — Playwright drops the code (§2), and
Veyra's messages don't contain it. The attempt scores 12/15 with
the other 12 checks passing, so the mechanism works; only the
code-assertion is unexpressible. Per the plan ("report it as a
blocker — do not silently drop it"): no assertion was relaxed,
reworded, or dropped; the script was reverted to the original
at that point and the decision left to the parent. Candidate
resolutions for the parent: (a) keep the three error checks on
the raw-WS transport (partial retirement — timezone keeps a
small raw phase for the code assertions only); (b) accept a
transport-faithful re-expression of the three checks against
the server's message text (`missing timezoneId` / `invalid
timezone name` / `cannot read timezone`) — a rewording the
plan forbids the builder from choosing alone; (c) leave the
timezone gate fully raw as-is. The parent chose (a) — see
§5.5; the shipped script is the hybrid (§1.2).

The attempt's session-creation stub (in the preserved attempt
file, and kept in the shipped hybrid, §1.2): if `newCDPSession`
throws, a stub is returned whose `send` rejects with the
creation error, so a negative control records a per-check
failing set instead of the gate aborting with zero checks
recorded. It never engages on a server with M148.

### §5.2 Adapter bug found empirically — `close()` must swallow `detach()` rejections

The first timezone attempt crashed AFTER the checks (no JSON
summary) with an unhandled rejection: `cdpSession.detach: Target
page, context or browser has been closed`. Cause: the adapter's
`close: () => session.detach()` returns a promise; the timezone
script calls `close()` on both sessions as its last statements,
and `browser.close()` in the `finally` tears the connection down
while the detaches are still in flight — the rejections are
unawaited, so Node crashes. The old raw `ws.close()` never
rejected. Fix (both scripts): `close: () => {
session.detach().catch(() => {}); }`. Network-auth had the same
latent hazard (its `close()` calls sit in per-check `finally`
blocks, so the detaches settled before `browser.close()` — it
passed 8/8 before the fix, and still passes 8/8 after it). No
check was touched.

### §5.3 Orphan server + `ETXTBSY` — check for running servers before swapping binaries

The first timezone-negctl attempt failed before running: the
`cp` of the M146 binary hit `Text file busy` because a `veyra
devtools` server (PID 45615, from the preceding gate run) was
still alive — `server.kill()` (SIGTERM) in the gate's `finally`
had not reaped it yet. The run was NOT executed (no log file),
the binary was never swapped (sha stayed `fe6300f4…`), and the
revert/restore steps in that command never ran. Recovery: killed
PID 45615 by PID (SIGTERM, verified gone), then re-ran the whole
negctl sequence from the swap step. Lesson: before any binary
swap, `pgrep -x veyra` and kill stragglers by PID first; never
`pkill -f` (matches the exec shell's own command line). The
service also restarted once mid-verify (the revert/restore
command); every step of it had in fact applied — re-checked file
by file before continuing (attempt preserved, script reverted
at that point, binary `fe6300f4…`, no strays). The revert was
later superseded by the hybrid (§1.2, §5.5).

### §5.5 Resolution — option (a) HYBRID (parent's call)

The parent chose (a): retire the raw-WS workaround where it
can be retired, keep a minimal raw session where the driver
cannot express the assertion. Rationale, recorded here so
the choice is auditable:

- (b) re-expression against the server's message text
  (`missing timezoneId` / `invalid timezone name` /
  `cannot read timezone`) was REJECTED: it would drop the
  `-32602` code assertion, which is the protocol contract
  for an invalid-params rejection. A server that returned
  the right message with the wrong code (e.g. -32600, or a
  plain string error with no code) would pass a
  re-expressed gate. The code is the assertion; the message
  is only its carrier.
- (c) leave the timezone gate fully raw was REJECTED: it
  leaves the milestone half-done for no gain — 12 of the
  15 checks are fully expressible through
  `newCDPSession`, and the hybrid proves it (15/15).
- (a) keeps every assertion byte-identical (the 3 error
  checks still assert `err.includes('-32602')` on the
  rejection string, now built by the raw client from the
  JSON-RPC error object, exactly as in M147) and retires
  the workaround for the other 12. The remaining raw
  surface is one `connectRaw` + one page-A session, used
  by 3 checks, with the reason written in the script
  header — not a silent leftover.
- The hybrid's negctl (§3.2) confirms the raw path is a
  real gate, not a formality: on the M146 binary the
  error checks fail as `-32601` (method absent), i.e. the
  code is observed and it discriminates.

### §5.6 No other deviations

No engine change, no BiDi change, no pin change. No new scripts.
`playwright-target-attach-browser.mjs` checks 7–9 untouched, no
`cdp-*.mjs` script touched, five-gaps/windows1252 logic untouched,
no diag script touched. The binary in place after the battery
was still `fe6300f4…` this time (unlike M146–M148, where the
cargo-test rebuild left `c962c455…`); the preserved binary was
still restored explicitly (cp + cmp + sha256) before the suites,
per the plan.

## §6. Verification tallies (builder)

- Builds debug + release exit 0; binary reproduces the preserved
  `fe6300f4…` (debug) / `7f22f346…` (release) exactly.
- Gates (fixed tree): network-auth rewritten **8/8** (original
  8/8); timezone HYBRID **15/15** (original 15/15; full-session
  attempt 12/15 — §5.1); five-gaps CDP **48/48**, windows1252 CDP **6/6**
  (unchanged, M147 counts).
- Negctl: rewritten network-auth on M145 **2/8** {1,5} (same
  failing set as the M146 original negctl); timezone HYBRID on M146
  **2/15** (passes {baseline, clear-restores} only; error checks
  fail as -32601). See §3.2 for the conflation note.
- Battery: default **1722/0**, realtext **1742/0**, nodefault
  **1722/0 effective** (1721/1 as-run — the single failure is the
  known `m12_probe_layouts_stay_out_of_phases` flake,
  process-wide probe counters, order-sensitive by construction;
  isolated re-run 1/1 pass, `flake-m12-isolated.log`), stub
  **66/0**, true-nodefault **73/47** (failed-name SET identical
  to M147, diff empty), fuzz **2000/2000, 0 panics** (slowest
  946 µs, #1710), M11 style + geometry hash tests ok,
  cross-check **5325/47**. Delta vs M149: **+0/+0/+0/+0**.
  The battery was run once in the first round and NOT re-run
  after the hybrid landed: no engine change, same tree, same
  binary — a gate-script change moves no battery count.
- Regressions: **179/179 as-run** (no Wikipedia flake this run;
  wiki passed as-run 9,388 ms / 146,854).
  The rewritten network-auth gate passes 8/8 inside regressions;
  timezone (HYBRID) 15/15, five-gaps-cdp 48/48,
  windows1252-cdp 6/6 inside regressions. Re-run after the
  hybrid landed (`regressions-driver-hybrid.log`); the first
  run (original timezone script) was also 179/179.
- Probes: modern **11/11 BiDi, 11/11 CDP**; old probe **3/3
  as-run**.
- Raw: **16/16**. Gate 3: **23/23**.
- jscompat: **78/0/0 BiDi, 78/0/0 CDP**, cross-path (`veyra
  both`) **6/6**.
- The preserved binary (`fe6300f4…`) was still in place after
  the suites (sha re-checked at the end).

## §7. Parent verification (independent)

### §7.1 Builds

- No engine change: the binary in place is `fe6300f4…` /
  `7f22f346…`, verified by sha at the end of both builder
  rounds and again after my own gate runs. I did NOT rebuild
  — no Rust source changed in this milestone, so a rebuild
  would be a no-op; the binary's identity is established by
  sha at every step (the follow-up's round did rebuild
  debug + release, exit 0, reproducing the preserved shas
  exactly).

### §7.2 The `-32602` blocker (verified three ways, own reads)

- The original timezone checks assert
  `err.includes('-32602')` (:172/175/178).
- The OLD raw adapter built rejections as `` `Protocol error
  (${msg.error.code}): ${msg.error.message}` `` — the code
  was visible because the raw client read the JSON-RPC
  error object itself.
- Playwright 1.65.0 `coreBundle.js`: the CDP path rejects
  via `setMessage(object.error.message)` — the rejection
  carries only the message. The `error.code` hits in the
  bundle are unrelated paths (self-signed-cert handling,
  SOCKS, JS-error serializers). Decisive evidence is
  runtime, not textual: the 12/15 attempt log shows the
  actual rejection strings with no code anywhere
  (`Protocol error (Emulation.setTimezoneOverride):
  cannot read timezone "Mars/Olympus": …`).
- Veyra's server messages contain no code
  (`server.rs:4540–4549`, `timezone.rs:83–106`):
  `"missing timezoneId"`, `"invalid timezone name: …"`,
  `"cannot read timezone …: …"` — `INVALID_PARAMS` is the
  JSON-RPC error code, not part of the message.
- Verdict: the blocker is real — a transport property, not
  a Veyra bug and not a gate bug. The builder was right to
  stop and not relax anything.

### §7.3 The hybrid (own diff read)

- Diff of the shipped hybrid against
  `~/workspace/m150-logs/orig/playwright-timezone-cdp.mjs`:
  adapter swap only (`rawA`/`rawB` → `sessionA`/`sessionB`),
  `connectRaw` restored for page A only (`rawB` gone),
  error checks (5–7) via `rawA` with the `-32602`
  assertion intact, both sessions closed at the end. No
  check body changed. The header explains why the raw path
  must stay.
- My call (a), recorded in eval §5.5 with its rationale:
  (b) re-expression was rejected because it would drop the
  protocol-contract code assertion — a server returning the
  right message with the wrong code would pass a
  re-expressed gate; (c) was rejected because it leaves the
  milestone half-done for no gain. I endorse that
  reasoning: the code IS the assertion; the message is only
  its carrier.
- Correction to the eval (parent edit, §1.1): "(the only
  repo change)" was stale once the timezone script became
  the second repo change — fixed to "(the first of two repo
  changes; the second is §1.2)".

### §7.4 Gate 1 (own runs)

- network-auth rewritten **8/8** (exit 0), timezone hybrid
  **15/15** (exit 0), five-gaps **48/48**, windows1252
  **6/6** — all my own runs, matching the builders'.
- Own error, owned: my first attempt at these four runs
  failed (exit 1) because I redirected node output into
  `~/workspace/m150-logs-v/` BEFORE creating the directory
  — the same mistake as M149. Re-ran after `mkdir`; all
  exit 0. Second time in two milestones; the lesson is now
  in AGENTS.md: create the log dir before any redirect
  into it.

### §7.5 Suites (builder logs verified + own spot-checks)

- Battery (round 1, verified from builder logs): default
  **1722/0**, realtext **1742/0**, nodefault **1721/1
  as-run → 1722/0 effective** (the known
  `m12_probe_layouts_stay_out_of_phases` flake, isolated
  1/1 per eval — NOT the M149 segmentation flake, which
  did not recur), stub **66/0**, true-nodefault **73/47**
  (failed-name SET identical to M147, diff empty —
  verified), fuzz **2000/2000, 0 panics** (slowest 946 µs,
  #1710), M11 style + geometry hash tests ok, cross-check
  **5325/47**. NOT re-run after the hybrid — correctly:
  no engine change, same tree, same binary; the follow-up
  stated this explicitly.
- Regressions re-run (follow-up logs, verified):
  **179/179 as-run** (wiki as-run 9,388 ms / 146,854).
  Raw **16/16**, Gate 3 **23/23**, probes modern **11/11
  BiDi, 11/11 CDP**, old probe **3/3 as-run**, jscompat
  **78/0/0 BiDi, 78/0/0 CDP**, cross-path **6/6**. Delta vs
  M149: **+0/+0/+0/+0**.

### §7.6 Negative controls (verified from logs)

- Network-auth rewritten on the M145 binary: **2/8,
  passing exactly {1, 5}** — the same failing set as the
  M146 original negctl; checks 2/4 fail at
  "`browserContext.newCDPSession: Protocol error
  (Target.attachToBrowserTarget): Method not found`".
- Timezone hybrid on the M146 binary: **2/15, passing
  exactly {baseline, clear-restores}** (vacuous, same as
  the attempt). The 3 error checks fail as "`Protocol
  error (-32601): Method not found`" — the raw path
  observes the code and discriminates it. The 10 session
  checks fail with the stub creation error.
- Conflation note (agree with eval §3.2): both pre-fix
  binaries predate M148, so the negctls prove fix+M148
  jointly, not the fix alone. The fix-alone
  discrimination stands on (a) equivalence with the
  original gate on the fixed tree, (b) the original gates'
  own negative controls, (c) the mechanism.

### §7.7 Verdict: PASS

- M150 does what the plan asked, with one honest scope
  adjustment: the raw-WS workaround is retired where the
  driver can express the assertions (network-auth fully,
  timezone 12/15), and kept minimally where it cannot (3
  error checks). No assertion relaxed, no engine change,
  delta +0. Durable rule: any future gate that must assert
  a CDP error code needs raw WS — Playwright cannot see
  it. The adapter bug (§5.2) and the orphan-server lesson
  (§5.3, now in AGENTS.md) are both recorded.
