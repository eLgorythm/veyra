# M148 Evaluation — `Target.attachToBrowserTarget` (CDP)

## §0. Summary

Playwright's `browser.newBrowserCDPSession()` and
`context.newCDPSession(page)` now work against Veyra, retiring the
raw-WebSocket workarounds the M146/M147 gates used (`GET /json/list`
→ `webSocketDebuggerUrl`). One source file changed
(`crates/veyra-devtools/src/server.rs`), zero engine change, zero
BiDi change, zero new dependencies. CDP methods 83 → 84.

The headline finding of this milestone is in §5.1: the plan's §0
"correction" of the inherited mechanism claim was itself an
oversimplification, and the repro — not the plan, not the record —
settled what Playwright actually needs.

## §1. What shipped

### §1.1 `Target.attachToBrowserTarget` — new arm (`server.rs:2640–2656`)

One arm in the shared Target dispatch, directly before
`attachToTarget`. No parameters (unknown params ignored, following
the `flatten` precedent); returns `{ "sessionId": <id> }`.
Implementation reuses the existing browser branch of
`attachToTarget`: `self.new_session(None)` — a browser-level session
with no target and no execution context, emitting NO event. No new
session machinery, no new struct.

Session semantics (already in the code, now pinned by the gate):
a browser session addresses NO target (`session_target` → `None`,
`require_target` → `-32602` for `Page`/`Runtime`/other target
methods); `Browser.*` and `Target.*` work through it; commands
carrying its `sessionId` resolve via `resolve_session` →
`SessionKey::Named`; events for it are tagged with the `sessionId`
in flat mode.

### §1.2 Detach edge — no bogus `executionContextDestroyed` (`server.rs:2698–2720`)

`Target.detachFromTarget` unconditionally pushed a
`Runtime.executionContextDestroyed` event with the detached
session's `context_id`. But `Session::new` assigns a FRESH
`context_id` from `NEXT_CONTEXT_ID` even for browser sessions
(`server.rs:1170–1174`), while a browser session's attach emits
no `executionContextCreated` — so detaching one would have
announced the destruction of a context that never existed. Fix:
the arm now destructures `detach_session`'s
`(Option<u64>, u32)` return and pushes the event only when
`target_id.is_some()` (line 2711). Detaching a page session is
unchanged (the event still arrives).

### §1.3 `Target.getTargets` browser entry `attached` flag (`server.rs:2547–2554`)

The browser entry's `attached` was hardcoded `false` even while a
browser session existed (page entries already computed it from
live sessions). One expression in the same arm region, as the plan
allowed: `attached` is now
`self.sessions.values().any(|s| s.target_id.is_none())`.
Page-entry behaviour untouched.

### §1.4 Target discovery events reach browser sessions (`server.rs:1786–1803`, `5944–5970`)

`event_texts` broadcast `Target.targetCreated` /
`targetDestroyed` / `targetInfoChanged` as PLAIN connection-level
texts (only when `discover` is on), so Playwright's browser object
(the root session) saw them — but a browser CDP session only
receives messages carrying its `sessionId` (Playwright routes by
sessionId), so it saw none of them. Fix: new predicate
`is_target_discovery_event` (line 1788, next to `with_session_id`)
plus a block at the end of `event_texts` that emits a
`with_session_id` copy of each discovery event for every browser
session on the connection, IN ADDITION to the plain one (the root's
page tracking relies on the plain copy). `attachedToTarget` /
`executionContextCreated` are deliberately NOT duplicated: they
belong to the target's own session, and the root already handles
them. The tagging only copies texts already in `out`, so with
`discover` off nothing is emitted, exactly as before.

## §2. Protocol facts (live text, read BEFORE code)

- `Target.attachToBrowserTarget`: no parameters, returns
  `{ "sessionId" }` — "Attaches to the browser target, only uses
  flat sessionId mode." Verified from the in-repo
  `browser_protocol.json` (`devtools-protocol` 0.0.1717327,
  `crates/veyra-bidi/tests/client/node_modules/devtools-protocol/json/browser_protocol.json`).
- `Target.attachToTarget`: `{ targetId, flatten? }` →
  `{ sessionId }`. `Target.detachFromTarget`:
  `{ sessionId, targetId? }` → `{}` (Veyra requires only
  `sessionId`).
- Playwright 1.65.0 (`coreBundle.js`, verified by the parent and
  re-verified by the builder): `createBrowserSession()` sends
  `Target.attachToBrowserTarget` on the root session;
  `_clientRootSession()` lazily creates that session;
  `newCDPSession(page)` calls `_clientRootSession()` and then
  `attachToTarget(page targetId)` on it. So BOTH Playwright calls
  need `attachToBrowserTarget` — the final step of `newCDPSession`
  is `attachToTarget`, but obtaining the root session requires
  `attachToBrowserTarget` first (§5.1).

## §3. Gate — repro-first

### §3.1 Repro (unfixed tree, M147 binary `ab213e14…`)

Scratch script `crates/veyra-devtools/tests/client/repro-m148.mjs`
(log `~/workspace/m148-logs/repro-unfixed.log`):

| probe | outcome (verbatim) |
|---|---|
| (1) `browser.newBrowserCDPSession()` | FAIL — `browser.newBrowserCDPSession: Protocol error (Target.attachToBrowserTarget): Method not found` |
| (2) `context.newCDPSession(page)` | FAIL — `browserContext.newCDPSession: Protocol error (Target.attachToBrowserTarget): Method not found` |
| (3) raw `Target.attachToTarget` with the browser targetId from `GET /json/list` | OK — `{ "sessionId": "veyra-00000003" }` (control: the session machinery exists) |
| (4) raw `Target.attachToBrowserTarget` | FAIL — `code -32601: Method not found` |
| `/json/list` lists the browser target | OK — `{ "id": "browser-1", "type": "browser", "webSocketDebuggerUrl": "ws://127.0.0.1:44973/devtools/browser/browser-1" }` |

The repro set the scope: implement the arm (§1.1–§1.4). No engine
cause was found; nothing outside `server.rs` was touched.

### §3.2 Gate script

New script
`crates/veyra-devtools/tests/client/playwright-target-attach-browser.mjs`
(9 checks; Playwright for 1–6, raw WebSocket for 7–9 — the detach
extras are plain connection-level messages, which Playwright's
session objects cannot observe after disposal):

1. `browser.newBrowserCDPSession()` returns a session.
2. `Browser.getVersion` through it returns `protocolVersion`
   (string).
3. `Target.getTargets` through it lists the browser target first
   (kind `"browser"`, `attached: true`) AND a page target.
4. `context.newCDPSession(page)` + `Runtime.evaluate("1+1")` → `2`.
5. `Runtime.enable` through the page session, then a throwing
   evaluate → `Runtime.exceptionThrown` arrives on that session.
6. A NEW page while the browser session is attached →
   `Target.targetCreated` arrives on the browser session.
7. Raw WS: detach a browser session → `{}` and NO following
   `Runtime.executionContextDestroyed`.
8. Raw WS: a command with the dead `sessionId` → `-32602`
   "Unknown session id".
9. Raw WS: detach a page session → `{}` AND the
   `Runtime.executionContextDestroyed` event still arrives.

Gate on the fixed tree: **9/9** (log
`~/workspace/m148-logs/gate-fixed.log`; re-run on the restored
preserved binary: **9/9**, log `gate-restored.log`). Notable
values: `protocolVersion: "1.3"`; `targetCreated` arrived with
`targetId=3`; dead-session error verbatim
`code -32602: Unknown session id: veyra-00000007`; check 9 saw
exactly 1 destroyed event.

## §4. Negative control

Gate run on the UNFIXED tree (M147 binary `ab213e14…`) BEFORE the
fix (log `~/workspace/m148-logs/negctl.log`): **1/9**, failing
exactly {1,2,3,4,5,6,7,8}, check 9 passing — matching the plan's
§4 expectations exactly, including the UNKNOWN check 4, which
failed with the `attachToBrowserTarget` error (repro §3.1, row 2).

| check | old tree |
|---|---|
| 1 newBrowserCDPSession | FAIL — `Protocol error (Target.attachToBrowserTarget): Method not found` |
| 2 getVersion via browser session | FAIL — no browser session |
| 3 getTargets via browser session | FAIL — no browser session |
| 4 newCDPSession evaluate | FAIL — `Protocol error (Target.attachToBrowserTarget): Method not found` |
| 5 exceptionThrown on page session | FAIL — no page session |
| 6 targetCreated on browser session | FAIL — no browser session |
| 7 detach browser, no destroyed event | FAIL — `code -32601: Method not found` |
| 8 dead session errors | FAIL — `code -32601: Method not found` |
| 9 detach page, destroyed arrives | PASS — `detach={} destroyedSeen=1` |

## §5. Deviations from the plan

### §5.1 The plan's §0 "correction" was itself an oversimplification — repro settled it (parent's premise, corrected by evidence)

The plan stated, as a correction of the M146 record, that
`context.newCDPSession(page)` goes through
`Target.attachToTarget` (page target) and that only
`newBrowserCDPSession` uses `Target.attachToBrowserTarget`.
That is true of the FINAL step but false of the call: Playwright
1.65.0's `newCDPSession` first obtains the root session via
`_clientRootSession()`, which lazily calls
`createBrowserSession()` → `Target.attachToBrowserTarget` on the
root connection, and only then sends `attachToTarget(page
targetId)` on that session. The builder verified both links in
`coreBundle.js` (`_clientRootSession` def,
`createBrowserSession` at the `attachToBrowserTarget` call site),
and the repro proved it live: `newCDPSession` fails on the old
tree with the `attachToBrowserTarget` error, not an
`attachToTarget` error. Consequence: the M146 gate comment ("it
goes through `Target.attachToBrowserTarget`") was right IN EFFECT
and the plan's correction was wrong in the same sense — the
milestone's scope is unchanged (one arm fixes both calls), but
the record now states the full chain. No plan change was needed
mid-build; the repro-first step (§1.1) is what caught it, which
is the process working.

### §5.2 `/tmp` is a full 512M tmpfs — and a clobbered binary is invisible to cargo

Two environment traps hit during verification, both recorded so
the parent does not have to rediscover them: (a) `/tmp` is a
`tmpfs` of 512M, 100% full at the time — a `cp` of the fixed
binary to `/tmp` failed with `ENOSPC` (partial file removed;
workspace disk has 77G free). Never stage binaries in `/tmp`.
(b) After the negctl, the builder's first `cargo build` was a
NO-OP that left the M147 binary in place: cargo tracks input
fingerprints, not its own output, so overwriting
`target/debug/veyra` with an older binary is invisible to it
and a rebuild does nothing. The fix is `touch` the edited source
and rebuild — the forced rebuild reproduced the fixed binary
sha256 `fe6300f4…` exactly (deterministic). The fixed binary was
then preserved FIRST (`~/workspace/m148-logs/fixed-bin/`,
cmp-clean) before any further suite ran.

### §5.3 Cargo-test rebuild hash for this tree

The engine smoke (`cargo test -p veyra-net`) rebuilt the bin
target to sha256 `c962c455…` (same source, different bytes —
the M146/M147 lesson). The battery ran against the test-profile
build, as in M147; the preserved `cargo build` binary
(`fe6300f4…`) was restored (cmp + sha256) before the gate
suites, and the gate was re-run on it: 9/9.

### §5.4 Gate-script bug caught before the first run

The first draft of the gate recorded check 7 twice (once for the
raw attach success, once for the detach result — 10 results for
9 checks). Fixed before running: the attach result now only
gates entry into the check-7 block, and the non-string-sessionId
branch records check 7 as failed. No gate assertion was relaxed.

### §5.5 No other deviations

No new dependency. No BiDi change. No existing gate script
touched. The `Fetch.enable` + `handleAuthRequests` watchlist item
(§5 of the plan) was checked in code: `Fetch.enable` on a
browser session fails cleanly via `require_target` (`-32602`,
"this method requires an attached target session") because a
browser session has no target — no `None` key can enter the
M146 auth refcount (it is keyed by target id, written only from
sessions with `Some(target_id)`).

## §6. Verification tallies (builder)

- Builds debug + release exit 0; exactly the 3 pre-existing
  warnings (`veyra-js`: `bindings.rs:923`, `bindings.rs:944`,
  `observer.rs:215` — "variable does not need to be mutable";
  the 4th `grep -c "^warning"` hit is the summary line
  "`veyra-js` (lib) generated 3 warnings", not a warning).
  Fixed binary sha256
  `fe6300f4229e3e25c533b80b0f65931408b10047313fe418cd18be40f930408e`
  (debug), release
  `7f22f346c5ea550be0fcd7cd5851bfb8958c595d798aeda0fc5695551e7ecb73`,
  preserved at `~/workspace/m148-logs/fixed-bin/` (cmp-clean).
- Gate: **9/9** on the fixed tree; **9/9** re-run on the restored
  preserved binary.
- Negctl (M147 binary): **1/9**, failing exactly {1–8}, check 9
  passing (§4).
- Engine smoke: `cargo test -p veyra-net --lib net_tests`
  **41/0**.
- Battery (re-run from scratch after a VM restart killed the
  first attempt mid-`default` at ~08:32 UTC — the driver died
  with the VM, the partial default log was discarded, never
  tallied): default **1722/0**, realtext **1742/0**, nodefault
  **1722/0**, stub **66/0**, true-nodefault **73/47** (failed-name
  SET identical to M147, diff empty), fuzz **2000/2000, 0
  panics** (slowest 971 µs, #1710), M11 style + geometry hash
  tests ok, cross-check **5325/47**. Delta vs M147:
  **+0/+0/+0/+0**.
- Regressions: **178/179 as-run → 179/179 effective**. The single
  failure is `playwright-wikipedia.mjs` — the known DEBUG-binary
  10 s goto flake (`FAIL: goto failed: page.goto: Timeout 10000ms
  exceeded.`). Proof per the standing procedure (30 s copy +
  release binary, diff-verified, copy deleted): exit 0, goto
  6,667 ms, `bodyChars: 146845` (baseline ~146k), log
  `~/workspace/m148-logs/wiki-proof.log`. The new gate passed
  inside regressions (9/9 in its reg log). The §1.5 routing
  tripwires passed inside regressions too: the M141 silence gate
  5/5 cycles, the combined gate 13/13.
- Raw: **16/16**. Gate 3: **23/23**.
- jscompat: **78/0/0 BiDi, 78/0/0 CDP**, cross-path (`veyra both`)
  **6/6**.
- Probes: modern **11/11 BiDi, 11/11 CDP** (per-site
  `firstFailure: null` counted from the reg logs). Old probe:
  **2/3 as-run → 3/3 effective** — Wikipedia failed with the same
  10 s goto timeout as the regressions gate; the same release
  proof above (6,667 ms) covers it.
- The preserved binary (`fe6300f4…`) was still in place after the
  suites (sha re-checked at the end).

## §7. Parent verification (independent)

### §7.1 Own builds reproduce the binary exactly

- `touch crates/veyra-devtools/src/server.rs && cargo build --offline`
  (debug + release), both exit 0; debug sha256 `fe6300f4…` and release
  `7f22f346…` — byte-identical to the builder's preserved binary. This
  also confirms the §5.2 forced-rebuild claim: a touch + rebuild
  reproduces the hash deterministically.
- Exactly the 3 pre-existing warnings (`bindings.rs:923`,
  `bindings.rs:944`, `observer.rs:215`); the 4th `grep -c "^warning"`
  hit is the summary line, as the builder noted.

### §7.2 Gate + negative control (own runs)

- Gate on the fixed binary: **9/9** (log
  `~/workspace/m148-logs-v/gate-attach-browser.log`).
- Negctl on the M147 binary (`ab213e14…`): **1/9**, failing exactly
  {1–8}, check 9 passing — matches the builder's run exactly,
  including the discriminating detail: check 4 (`newCDPSession`
  evaluate) fails with the `attachToBrowserTarget` error, not an
  `attachToTarget` error.
- Fixed binary restored after the negctl via `cp` + `cmp` + sha256
  (`fe6300f4…`) — NOT via `cargo build`, per the §5.2 lesson (a plain
  rebuild after a binary swap is a silent no-op).

### §7.3 The mechanism claim — the parent's plan correction was itself wrong, owned here

- I verified the builder's §5.1 independently in Playwright 1.65.0's
  bundled `coreBundle.js`: `async _clientRootSession()` (offset
  2030827) lazily calls `this._connection.createBrowserSession()`,
  and `createBrowserSession` sends `Target.attachToBrowserTarget` on
  the root connection. `newCDPSession(page)` calls
  `_clientRootSession()` first and only then `attachToTarget(page
  targetId)` on it.
- So the M146 gate comment ("it goes through
  `Target.attachToBrowserTarget`") was right IN EFFECT, and my M148
  plan §0 "correction" (only `newBrowserCDPSession` uses it) was the
  oversimplification. The repro settled it live: on the old tree
  `newCDPSession` fails with the `attachToBrowserTarget` error. Scope
  was unchanged — one arm fixes both calls — and the eval now states
  the full chain. The plan's §0 should be read with this correction.

### §7.4 Code reads (all four changes, in `server.rs`)

- Arm (2640–2656): one match arm before `attachToTarget`;
  `self.new_session(None)`; returns `{sessionId}`; no event. The
  comment above it records the full Playwright chain, including the
  §7.3 correction. Unknown params ignored, following the `flatten`
  precedent.
- Detach (2698–2720): `detach_session`'s `(Option<u64>, u32)`
  destructured; the `executionContextDestroyed` push is guarded by
  `target_id.is_some()` (line 2711). The hazard was real:
  `Session::new` (1170–1174) assigns a FRESH `context_id` from
  `NEXT_CONTEXT_ID` even for browser sessions, while a browser attach
  emits no `executionContextCreated` — so without the guard,
  detaching a browser session would have announced the destruction
  of a context that never existed. Gate check 7 (no destroyed event)
  + check 9 (page detach still emits exactly 1) pin both sides.
- getTargets flag (2547–2554): browser entry `attached` is now
  `self.sessions.values().any(|s| s.target_id.is_none())`; page
  entries untouched.
- Discovery tagging (helper 1786–1803; block 5944–5970):
  `is_target_discovery_event` matches exactly the three discovery
  methods; the block emits a `with_session_id` copy for every
  browser session IN ADDITION to the plain one (the root's page
  tracking relies on the plain copy). `attachedToTarget` /
  `executionContextCreated` deliberately NOT duplicated — they
  belong to the target's own session. With `discover` off, nothing
  is emitted, exactly as before (the block only copies texts already
  in `out`).
- Protocol text verified independently from the in-repo
  `browser_protocol.json` (devtools-protocol 0.0.1717327):
  `attachToBrowserTarget` — no parameters, returns `{sessionId}`,
  "Attaches to the browser target, only uses flat sessionId mode."
  (It is marked `experimental: true` in the protocol JSON; Veyra
  implements it unconditionally — noted, not a finding.)

### §7.5 Battery (own run, from scratch)

- default **1722/0**, realtext **1742/0**, nodefault **1722/0**, stub
  **66/0**, true-nodefault **73/47** (failed-name SET identical to
  M147, diff empty), fuzz **2000/2000, 0 panics** (slowest 976 µs,
  #1710), M11 style + geometry hash tests ok, cross-check
  **5325/47**. Delta vs M147: **+0/+0/+0/+0**. All phases clean
  as-run — the `microbenchmark_split_sane` flake that hit M147's
  parent realtext did not recur here.
- Binary-substitution caveat (same as M146/M147): the battery's
  cargo-test rebuild left the test-profile binary (`c962c455…`) in
  `target/debug/veyra`; the preserved `cargo build` binary
  (`fe6300f4…`) was restored (cp + cmp + sha256) before every gate
  suite below.

### §7.6 Remaining suites (own runs, preserved binary, sha re-checked `fe6300f4…` at the end)

- Regressions: **178/179 as-run → 179/179 effective**. The single
  failure is `playwright-wikipedia.mjs` — the known DEBUG-binary
  10 s goto flake (`FAIL: goto failed: page.goto: Timeout 10000ms
  exceeded.`). Proof per the standing procedure (30 s copy +
  release binary, diff-verified, copy deleted): exit 0, goto
  5,430 ms, `bodyChars: 146,854` (baseline ~146k), log
  `~/workspace/m148-logs-v/wiki-proof.log`. The new gate passed
  inside regressions (9/9 in its reg log); the §1.5 routing
  tripwires passed too — M141 silence gate 5/5 cycles, combined
  gate 13/13.
- Probes: modern **11/11 BiDi, 11/11 CDP** (per-site
  `firstFailure: null` counted from the reg logs); old probe
  **2/3 as-run → 3/3 effective** (Wikipedia failed with the same
  10 s timeout; the same release proof covers it).
- Raw: **16/16**. Gate 3: **23/23**.
- jscompat: **78/0/0 BiDi, 78/0/0 CDP**, cross-path (`veyra both`)
  **6/6**.

### §7.7 `repro-m148.mjs` — deleted

- The builder left the repro script in the devtools client dir.
  Decision: DELETE (done during verification). Its evidence is
  recorded in §3.1 + `~/workspace/m148-logs/repro-unfixed.log`; as
  scratch it has no future use, the gate now covers the behavior,
  and the standing rule is diag scripts are copied in and deleted
  after. It did not match any regression glob (`playwright-*`), so
  it never ran in the suites.

### §7.8 Verdict: PASS

- M148 does what the plan asked: Playwright's
  `browser.newBrowserCDPSession()` and `context.newCDPSession(page)`
  both work against Veyra, the detach edge and the getTargets flag
  are fixed in the same file, and discovery events reach browser
  sessions. One file, zero engine/BiDi change, zero regressions,
  delta +0. CDP 83 → 84.

## §8. Follow-ups and known limitations

- **Retire the raw-WS phases**: `playwright-network-auth.mjs`
  (M146) and the M147 gates still use the raw-WebSocket
  workaround (`GET /json/list` → `webSocketDebuggerUrl`) because
  `newCDPSession` did not work when they were written. Now that
  it does, those phases can be rewritten to use
  `context.newCDPSession(page)` directly — a gate simplification,
  recorded, not done here; the M146 gate stays green as-is.
- **`Target.attachedToTarget` on the browser session**: the
  §1.4 routing change tags only the three discovery events
  (`targetCreated` / `targetDestroyed` / `targetInfoChanged`).
  When a page auto-attaches, `attachedToTarget` still arrives
  plain (root only) — Chrome sends it to the auto-attach
  session. Veyra's `auto_attach` is connection-level, not
  per-session, so the faithful shape needs a per-session
  auto-attach model first.
- **Browser-session `Fetch.enable`**: fails cleanly via
  `require_target` (-32602) — there is no interception for the
  browser target, and none was invented (§5.5).
- **CDP method count**: 83 → **84**
  (`Target.attachToBrowserTarget`). The `devtools-protocol`
  JSON in the repo (0.0.1717327) already lists the method; no
  protocol-text change was needed.
- **`/tmp` tmpfs full + cargo no-op rebuild** (§5.2): standing
  environment notes — never stage binaries in `/tmp`; after any
  manual binary swap, `touch` the edited source before
  rebuilding, or cargo will silently leave the swapped binary
  in place.
