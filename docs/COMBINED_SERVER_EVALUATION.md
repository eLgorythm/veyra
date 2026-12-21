# M122 Evaluation — Combined CDP+BiDi server

## §0. Summary

**Verdict: DONE — the cross-driver gate is green both ways.**

One process, one `EngineActor`, two listeners: `veyra both`
binds :9222 (CDP) and :9223 (BiDi) on loopback, sharing one
engine thread, one broadcast event channel, and one shutdown
signal. A tab created over BiDi appears in CDP `/json/list`
with the same tab id and is attachable via Playwright
`connectOverCDP`; a tab created over CDP appears in BiDi
`browsingContext.getTree`; an evaluate in one protocol is
readable in the other; a close from either side stops the
whole process. The M111 §2.3 gate — unimplementable since
M111 — is implemented and green.

No engine change, no protocol change, no change to either
server's single-protocol `start` contract. The combined path
is additive: two new constructors (`start_shared`,
`start_with_actor`), one `serve` signature change
(`Option<JoinHandle>`), one new CLI module (`combined.rs`),
one new subcommand (`veyra both`).

## §1. Parent audit

Plan §1 (verified from the code, 2026-11-22) stands as the
audit for this milestone: the two structurally identical
`Server::start` functions, `EngineActor: Clone`,
`browser_ws_url`'s exactly-one consumer (GetVersion's
`ws_url` — the combined actor MUST carry the CDP browser
URL), the broadcast-shaped events (one channel, two
subscribers, no fan-out code), the per-crate
`NEXT_SERVER_ID` counters, the per-server shutdown (the
sharp edge), and the no-sharing list.

Two audit points were refined during the build (§3.1):
the BiDi state holds NO broadcast Sender of its own (the
actor carries it), so `start_with_actor` takes no
events-channel parameter and `SharedStart` returns none;
and the `serve` shape chosen is `Option<JoinHandle>`
(join iff `Some`), keeping one `serve` per crate.

## §2. Probes (pre-fix model + the one real finding)

No pre-fix probe of combined behavior was possible — there
was no combined server. The finding in this section came
out of the GATE, not a probe, and it is a pre-existing CDP
gap, not a combined failure:

**Playwright `page.evaluate` hangs on ANY pre-existing
tab.** While building the §2.2 gate, the first version
evaluated the BiDi-created tab through Playwright
(`connectOverCDP` → find page → `page.evaluate`) and hung
indefinitely (no timeout — the wait for the execution
context is not covered by Playwright's 30 s action
timeout). Isolated with two minimal probes (scripts
deleted after use — scratch, per the driver lesson):

- Probe 1: Playwright `connectOverCDP` against a fresh
  `veyra both`, evaluate on the pre-existing blank tab —
  connects in ~150 ms, `contexts: 1`, `pages: 1`, then the
  evaluate never returns (25 s watchdog).
- Probe 1b: the identical flow against a plain
  `veyra devtools` server — hangs identically. The bug is
  NOT combined-mode.
- Probe 2: the full gate step — BiDi tab navigated to a
  fixture, then Playwright evaluate on it — hangs
  identically (40 s watchdog). So it is not blank-tab-only:
  any tab created before Playwright connected is affected.

Mechanism (inferred from the evidence, not proven from
Playwright source): Playwright's `page.evaluate` waits for
the main frame's execution context, and its frame tracking
is fed by the frame events of tabs it attaches to at
connect time — a tab whose `frameNavigated` /
`executionContextCreated` it never saw never gets an
execution context in Playwright's model, so the evaluate
waits forever. Raw CDP `Runtime.evaluate` on the same tab
works (the devtools integration tests prove it on the
blank tab; the gate proves it on the navigated tab), so
the protocol path is fine — only Playwright's client-side
frame tracker is stuck.

Consequence for the gate (§3.2): the BiDi→CDP read goes
over the CDP protocol via raw `Runtime.evaluate`, while
Playwright proves the attach (the tab appears among the
default context's pages). The CDP→BiDi read needs no such
workaround: the CDP-created tab is Playwright's own
`context.newPage()`, so its frame tracking works, and the
read goes over raw BiDi `script.evaluate`.

Related standing record: the named follow-up "evaluate on
a never-navigated blank tab hangs (known limitation)" is
the same gap, now proven wider (any pre-existing tab, not
just blank ones) and with a live reproduction against
plain `devtools`.

## §3. What shipped

### §3.1 Design decisions (and where the audit was refined)

**Where the combined code lives: `veyra-cli`.** The two
server crates do not depend on each other; the CLI crate
depends on both. No new crate — the handle is one module
(`crates/veyra-cli/src/combined.rs`, ~200 lines) and owns
no protocol logic.

**`serve` takes `Option<JoinHandle<()>>`** (join iff
`Some`). One `serve` per crate; the single-protocol
`start` passes `Some(engine_thread)` (byte-identical
behavior — its contract is untouched), the combined
constructors pass `None`. The alternative (a separate
combined `serve`) would have duplicated the tokio
runtime + drain loop; the alternative (a combined `serve`
owning the handle) would have moved the join away from
the server that owns the listener. The `Option` keeps the
join decision at the call site that owns the thread.

**CDP owns the shared creation.**
`DevToolsServer::start_shared(port) ->
Result<SharedStart, ServerError>` (devtools `server.rs`)
binds, mints the ONE `browser_id` (its own
`NEXT_SERVER_ID`, as `start` does), builds the CDP
`browser_ws_url`, creates the broadcast channel (64) and
the shutdown channel, starts the ONE engine, and returns
`SharedStart { server, actor, engine_thread, shutdown_tx }`.
The broadcast channel is created here but NOT returned:
the actor already carries its Sender (its `events()` is
the subscribe side both servers use), and the BiDi state
holds no Sender of its own — this is the audit
refinement: the plan's "hand the actor and the two
senders to BiDi" became "hand the actor and the shutdown
Sender", because the second sender has nowhere to go
(the first `start_with_actor` draft took it and the
compiler proved it unused: `unused variable: events_tx`).

**BiDi takes the actor.**
`BidiServer::start_with_actor(port, actor, shutdown_tx)`
(bidi `server.rs`) binds, builds its state from the given
actor and the shared shutdown Sender, spawns its serve
loop with `None`. No `NEXT_SERVER_ID` mint (contrast
`start`, which mints and discards one): the combined
browser id is minted once, CDP side.

**The combined handle owns exactly three joins.**
`CombinedServer` (cli `combined.rs`) holds the two
servers + `engine_thread: Option<JoinHandle<()>>` and
holds NO actor clone of its own — the two states hold
the only clones. `shutdown()`: signal once (the shared
Sender — either side's `Browser.close` /
`browser.close`, or Ctrl-C in either serve loop, breaks
both loops), join both server threads, join the engine
thread exactly once, after both states dropped (the
engine thread exits when the last actor clone drops).
`wait()` is the same without signalling. Both are
idempotent; `Drop` calls `shutdown()`. Failure path: if
the BiDi bind fails, `SharedStart` drops — the CDP
server shuts its listener down via its own `Drop` and
the detached engine thread exits on its own once the
CDP state's actor clone drops.

**Interception and workers need no work.** The M50
refcount map (`interception_enabled`) is an
`Arc<Mutex<..>>` created inside `EngineActor::start`
(actor.rs:920–926, 1013) — both servers hold clones of
the SAME actor, so there is one map, keyed by tab id, by
construction (verified by read, per plan §2.3). M120
worker events flow through the actor's broadcast; both
servers subscribe to the same channel and handle them
per their own protocol. The M114 clock refresh sits at
the top of the actor loop's `Ok(cmd)` arm — one loop,
both protocols, no change.

**Loopback-only, both listeners.** Both constructors
keep their `debug_assert!(local.ip().is_loopback())`,
and the unit test asserts the bound addresses (§3.3).
Negative check (plan §2.2.7): not applicable — the bind
address is hardcoded `127.0.0.1` in both constructors,
so a non-loopback bind is not expressible; the bound
addresses are the proof (recorded in the test).

### §3.2 The cross-driver gate (the M111 §2.3 gate)

Gate script:
`crates/veyra-bidi/tests/client/puppeteer-combined-bidi-cdp.mjs`
(13 assertions, permanent regression via the
`puppeteer-*.mjs` glob — regressions 137 → 138).
One script, both drivers, one `veyra both` process
(ephemeral ports, URLs read from stdout, never assumed).
Two runs: Run A (visibility + events + BiDi close),
Run B (fresh process + CDP close).

Run A, in order:

1. `(single-blank-list)` — `/json/list`: exactly ONE
   page target, `about:blank`.
2. `(version-ws-is-cdp)` — `/json/version`
   `webSocketDebuggerUrl` IS the CDP browser URL
   (the actor-carries-CDP-URL invariant, §1).
3. `(single-blank-tree)` — `getTree`: exactly ONE
   context, `about:blank`.
4. Puppeteer BiDi creates a tab, navigates to `/one`,
   sets `document.title = 'bidi-title'`.
5. `(bidi-tab-in-list)` — the tab appears in
   `/json/list` with the SAME id as its BiDi context id
   (BiDi context ids are engine tab ids as strings —
   dispatch.rs `context_id`).
6. `(cdp-attaches-bidi-tab)` — Playwright
   `connectOverCDP` lists the tab among the default
   context's pages.
7. `(cdp-reads-bidi-title)` — raw CDP
   `Runtime.evaluate` on the same tab reads
   `'bidi-title'` (see §2 for why the read is raw CDP,
   not Playwright `page.evaluate`).
8. `(event-bidi-to-cdp)` — the same raw CDP page
   session (`Page.enable`) sees `Page.loadEventFired`
   (or `Page.frameNavigated`) for a navigation started
   over BiDi (`page.goto('/two')`).
9. Playwright CDP creates a tab, navigates to `/one`,
   sets `document.title = 'cdp-title'`.
10. `(cdp-tab-in-tree)` — the CDP tab appears in
    `getTree` (the only `/one` context — the BiDi tab
    moved to `/two` in step 8, which is what makes this
    unambiguous).
11. `(bidi-reads-cdp-title)` — raw BiDi
    `script.evaluate` on that context reads
    `'cdp-title'`.
12. `(event-cdp-to-bidi)` — a raw BiDi subscriber
    (subscribed to `browsingContext` BEFORE the
    navigation — the M107 drain lesson) sees
    `browsingContext.navigationCommitted` with the
    right `context` for a navigation started over CDP.
13. `(bidi-close-stops-process)` — `browser.close`
    over BiDi: the process exits AND both ports refuse
    connections.

Run B (fresh process):

14. `(fresh-single-blank)` — one page target + one
    context at startup.
15. `(cdp-close-stops-process)` — `Browser.close` over
    raw CDP: the process exits AND both ports refuse
    connections.

Result: **13/13, exit 0** (log
`~/workspace/m122-logs/gate-combined.log`, ~2 s).
First version of the gate (Playwright `page.evaluate`
on the pre-existing tab) hung at assertion 6 — that
hang produced the §2 finding and the redesign above.

Supporting change: the bidi client dir gains
`playwright-core 1.65.0` — the cross-driver gate needs
both drivers in one script, and each client dir ships
only its own driver (bidi: puppeteer-core 25.18.1;
devtools: playwright-core 1.65.0). Installed with
`npm install --no-save playwright-core@1.65.0` (3 s,
registry reachable) and recorded in the bidi
`package.json` dependencies (same `1.65.0` pin as the
devtools client dir), so a fresh `npm install`
reproduces the gate's needs.

### §3.3 Loopback unit test

`combined::tests::combined_binds_loopback_only_on_both_listeners`
(cli `combined.rs`): `CombinedServer::start(0, 0)`,
asserts both `local_addr().ip().is_loopback()`, the two
ports distinct, loopback connects work on both, then
`shutdown()`. Runs in the workspace battery phases
(default / realtext / nodefault) — see §4 for the +1
delta this causes (exactly one new test, no engine
change).

### §3.4 Files changed

- `crates/veyra-devtools/src/server.rs` — `SharedStart`
  + `DevToolsServer::start_shared` (new constructor);
  `serve` takes `Option<JoinHandle<()>>` (join iff
  `Some`); `start` passes `Some` (contract unchanged).
- `crates/veyra-devtools/src/lib.rs` — export
  `SharedStart`.
- `crates/veyra-bidi/src/server.rs` —
  `BidiServer::start_with_actor(port, actor,
  shutdown_tx)` (new constructor); `serve` takes
  `Option<JoinHandle<()>>`; `start` passes `Some`
  (contract unchanged).
- `crates/veyra-cli/src/combined.rs` (new) —
  `CombinedServer` + `CombinedError` + the loopback
  unit test.
- `crates/veyra-cli/src/main.rs` — `mod combined;`
  help line, `veyra both [--cdp-port 9222]
  [--bidi-port 9223]` arm (prints both endpoints the
  way the two subcommands do; `wait()` blocks until
  Ctrl-C or a close on either side).
- `crates/veyra-bidi/tests/client/puppeteer-combined-bidi-cdp.mjs`
  (new) — the cross-driver gate, 13 assertions.
- `crates/veyra-bidi/tests/client/package.json` —
  `playwright-core 1.65.0` added to dependencies.
- No engine file touched. No protocol file touched.
  `veyra devtools` and `veyra bidi` keep working
  unchanged (verified by the regressions suite, §4).

## §4. Verification tallies (parent runs)

Builds: debug + release `cargo build --offline`, both
exit 0. Warnings = the same 3 pre-existing
(`bindings.rs:893/914`, `observer.rs:215`) — zero new
warnings from this milestone (two transient warnings
during the build were fixed before the final build: an
unused `events_tx` parameter, §3.1, and dead-code
accessors on the combined handle).

- Cross-driver gate (§3.2):
  `puppeteer-combined-bidi-cdp.mjs` **13/13, exit 0**
  (log `~/workspace/m122-logs/gate-combined.log`, ~2 s),
  standalone and inside the regressions suite.
- Loopback unit test (§3.3):
  `combined_binds_loopback_only_on_both_listeners`
  **1/1** (`cargo test -p veyra-cli combined`, 0.03 s).
- Battery: **default 1564/0, realtext 1584/0, nodefault
  1564/0, stub 52/0, TND 73/47, fuzz 2000/2000 (0
  panics, slowest 10,700 µs #0), M11 ✓✓, cross-check
  4837/47** — M121's numbers +3 (1563→1564,
  1583→1584, 1563→1564; cross-check 4834→4837): exactly
  the ONE new loopback unit test × 3 phases. Zero
  failures anywhere; TND exit 101 is the expected
  baseline (pre-existing js-dependent failures).
  Battery ran 10:20:28–10:33:59 WIB (~13.5 min), all
  phases exit 0 except TND.
- Regressions: **138/138, 0 fail** (M121: 137 — +1 is
  the new cross-driver gate, via the `puppeteer-*.mjs`
  glob; its regression log re-confirms 13/13).
- Raw: **14/14, 0 fail**.
- Gate 3: **23/23, 0 fail**.
- Probes: BiDi modern probe **11/11 sites, all
  `firstFailure: null`** (log `probe-bidi.log`);
  CDP modern probe **11/11 sites, all `firstFailure:
  null`** (log `probe-cdp.log` — the full 11-site list,
  not the 3-site run M121 recorded); old probe **3/3
  as-run** (log `probe-old.log`: example, hackernews,
  wikipedia — goto 9,029 ms, innerText 109,512,
  textContent 146,731). Wikipedia CDP probe: goto
  9,258 ms, innerText 109,512. Wikipedia BiDi probe:
  goto 9,587 ms, innerText 109,493 (the small
  CDP-vs-BiDi innerText difference is the standing
  driver-measurement difference, not a regression).
- Suite: regressions 137 → **138**.

No flakes in any suite this milestone.

## §5. Deviations

1. **Plan §2.2.2, the BiDi→CDP read is raw CDP, not
   Playwright `page.evaluate`.** Playwright's own
   evaluate hangs on any pre-existing tab (§2) — a
   pre-existing CDP gap, proven against plain
   `devtools`. The gate still proves the plan's
   substance (Playwright attaches to the tab; the CDP
   protocol reads the title the BiDi side set) and
   gains an extra assertion (`cdp-attaches-bidi-tab`)
   for the attach half. The hang is recorded as a
   named follow-up (§6), not silently worked around.
2. **Plan §1, "hand the actor and the two senders to
   BiDi" → actor + shutdown Sender only.** The BiDi
   state holds no broadcast Sender (the actor carries
   it); the compiler proved the second sender unused
   (§3.1). `SharedStart` returns no events channel.
3. **Plan §4 battery numbers move by exactly +1 per
   phase** (the §3.3 loopback unit test): default /
   realtext / nodefault each gain one test; cross-check
   moves by +3. Zero engine delta — the move is the
   one new CLI test, named in §4.
4. **`serve` signature change in both crates** (plan
   offered it as one of two shapes; the `Option`
   shape was chosen — §3.1). The single-protocol
   call sites pass `Some`, so the behavior is
   identical; the regressions suite (§4) is the
   proof.

## §6. Follow-ups (named, not authorized)

- The THREE Testing efforts (capability-aware re-run,
  Puppeteer BiDi vs Playwright CDP audit, JavaScript
  Standard Compatibility Tests) — El's trigger: run
  AFTER the chain finishes entirely, i.e. after THIS
  milestone. The parent sends the order to the Testing
  Veyra chat then, not before.
- **Playwright `page.evaluate` on a pre-existing tab
  hangs** (§2) — the frame/execution-context gap.
  Needs a CDP-side fix (frame + execution-context
  events for tabs attached after the fact) or a
  Playwright-side understanding of what it waits for;
  either way it is a real CDP gap now, with a live
  reproduction against plain `devtools`.
- Per-name gates for the other 23 window-reflecting
  names (M119 §6).
- `frameset.onload` (M119 §6).

## §7. Parent verification (parent only)

### §7.1 Builds

Debug + release `cargo build --offline`, both exit 0.
Warnings = exactly the same 3 pre-existing
(`bindings.rs:893/914`, `observer.rs:215`) — zero new.

### §7.2 Code reads (parent, from the tree)

- **`start_shared` — VERIFIED.** Mints ONE `browser_id`
  (its own `NEXT_SERVER_ID`), builds the CDP
  `browser_ws_url`, creates ONE broadcast channel (64)
  and ONE shutdown channel, starts ONE engine, spawns
  `serve` with `None`. The actor it returns carries the
  CDP URL — the `/json/version` invariant (§1) holds
  by construction, and the gate asserts it live
  (`version-ws-is-cdp`).
- **`start_with_actor` — VERIFIED.** Takes the actor +
  the shared shutdown Sender, mints NO browser id
  (contrast `start`, which mints and discards one),
  spawns `serve` with `None`. No events channel in
  the signature — the deviation from the plan is
  CORRECT: the BiDi state holds no broadcast Sender
  (the actor carries it); the compiler proved the
  second sender unused, and the parent's read confirms
  there is nowhere for it to go.
- **`serve` `Option<JoinHandle>` — VERIFIED.** Both
  crates: `start` passes `Some(engine_thread)`
  (contract byte-identical), the combined constructors
  pass `None`. The join decision sits at the call site
  that owns the thread — the right shape.
- **`CombinedServer` — VERIFIED.** Holds the two
  servers + the engine handle, NO actor clone of its
  own (the two states hold the only clones).
  `shutdown()` signals CDP first (the shared Sender
  breaks BOTH serve loops), joins both server threads,
  then joins the engine thread exactly once, after
  both states dropped. `wait()` is the same without
  signalling. Both idempotent; `Drop` calls
  `shutdown()`. The failure path in the doc (BiDi bind
  fails → `SharedStart` drops → CDP `Drop` shuts its
  listener, engine exits when the CDP actor clone
  drops) follows from the code as read.
- **Interception refcounts — VERIFIED by read.**
  `interception_enabled` is created inside
  `EngineActor::start` (actor.rs:920–926, 1013) and
  both servers hold clones of the SAME actor — one
  map, keyed by tab id, by construction. No change
  needed, none made.
- **No engine file touched** — confirmed by the
  parent's read of the changed-file list (§3.4):
  devtools `server.rs` + `lib.rs`, bidi `server.rs`,
  cli `combined.rs` + `main.rs`, one gate script, one
  `package.json` line. Nothing else.

### §7.3 Gate (parent's own run, final binary)

Cross-driver gate **13/13, exit 0** — all 13
assertions, both runs (Run A visibility + events +
BiDi close; Run B fresh process + CDP close). The
gate script has exactly 13 `check()` calls, matching
the plan's 13 assertions. Loopback unit test **1/1**
in the battery (see §7.5).

### §7.4 The Playwright hang — parent's independent check, claim REFINED

The builder's §2 claims Playwright `page.evaluate`
hangs on "ANY pre-existing tab". The parent
reproduced it with two watchdogged probes of its own
(logs `~/workspace/m122-logs-v/pw-hang-probe.log`,
`pw-bidi-nav-probe.log`; probe scripts deleted after
use, per the driver lesson):

- **Probe 1 (plain `veyra devtools`, no combined
  mode):** blank pre-existing tab → `page.evaluate`
  **HANG (>20 s)**. Same tab after `page.goto`
  (Playwright's own navigation) → evaluate returns
  `"Example Domain"` — NO hang.
- **Probe 2 (`veyra both`, the exact gate shape):**
  BiDi-created tab, navigated + titled over BiDi →
  Playwright evaluate over CDP **HANG (>20 s)**.

So the claim as written is TOO BROAD: a pre-existing
tab that Playwright itself navigates works fine. The
precise statement is: Playwright's `page.evaluate`
hangs on a tab whose navigation/frame events
Playwright never observed. That is consistent with
the builder's mechanism inference (Playwright's frame
tracking is fed by the frame events of tabs it
attaches to at connect time) and it CONFIRMS the
gate's redesign — the BiDi→CDP read is exactly the
hanging shape (BiDi-navigated tab), so raw CDP
`Runtime.evaluate` was the right call, not a
workaround for a combined-mode defect. The named
follow-up (§6) stands with this refined wording:
the fix belongs on the CDP side (frame +
execution-context events for tabs attached after the
fact) — a real CDP gap, now with a live reproduction
against plain `devtools` as well as combined mode.
The standing "evaluate on a never-navigated blank tab
hangs" follow-up is the same gap, now proven wider
(any tab whose navigation Playwright never saw, not
just blank ones) — and proven narrower in one
direction (a Playwright-navigated pre-existing tab
works).

### §7.5 Battery (parent's own run, final tree)

- default **1564/0**, realtext **1583/1 as-run →
  1584/0 effective** (the one failure is
  `measurer_counters_add_up` — the KNOWN flake;
  isolated re-run **1/1 pass, 1.86 s**),
  nodefault **1564/0**, stub **52/0**, TND **73/47**
  (exit 101, the expected baseline), fuzz
  **2000/2000, 0 panics** (slowest 10,600 µs #0),
  M11 **✓✓**, cross-check **4837/47**.
- The +3 delta vs M121 is EXACTLY the one new
  loopback unit test × 3 phases: the test name
  `combined_binds_loopback_only` appears 3 times
  across the three phase logs, once per phase, and
  nothing else moved. Zero engine delta, as the plan
  required (modulo the one named CLI test).
- The first battery run was clean (no restart this
  time); the probes run was killed by a VM restart
  mid-BiDi-probe (7/11 sites done) and re-run from
  scratch — see §7.7.

### §7.6 Regressions / raw / Gate 3 (parent's own runs)

- Regressions **138/138, 0 fail** (the +1 is the new
  cross-driver gate via the `puppeteer-*.mjs` glob;
  the driver mentions no gate by name — verified by
  read: the glob at line 15 covers it).
- Raw **14/14, 0 fail**. Gate 3 **23/23, 0 fail**.

### §7.7 Probes (parent's own runs, final tree)

- Modern probe BiDi **11/11** `firstFailure: null`
  (all 11 sites), CDP **11/11** `firstFailure: null`.
- Old probe **3/3 as-run** (example goto 280 ms,
  hackernews 973 ms, wikipedia goto 8,879 ms,
  innerText 109,512, textContent 146,727).
- No Wikipedia screenshot flake on the parent's runs
  this time.

### §7.8 Lightpanda comparison — a correction that validates this design

El asked for fresh Lightpanda research the same
evening (17:48 WIB, deep research, report at
`~/workspace/research_notes/lightpanda-combined-server-20261122-1048/report.md`).
Its headline CORRECTION to the prior research:
Lightpanda has NO single Browser serving both a CDP
and a BiDi connection — each connection gets its own
OS thread, its own `Driver` (CDP *xor* BiDi), its own
`Browser` (own V8 isolate); "combined" there means
one process, one listener, one event loop, shared
transport; the notification hub is per-connection, not
shared — a CDP connection can never see a BiDi
connection's targets, sessions, or events. **So
M122's model (one EngineActor, two protocol adapters,
full cross-visibility) is MORE combined than
Lightpanda's, not less.** That is a deliberate design
difference, not a gap: Veyra trades Lightpanda's
total per-connection isolation for a single shared
browser state — which is exactly what the M111 §2.3
gate (and the Testing audit's same-document
comparison) needs. The parent takes the report's
design notes as reference only (AGPL-3.0, read-only):
the per-connection hub rationale and the
per-target-state refactor (1.0.4) are worth
remembering if Veyra ever needs per-connection
isolation, but they are NOT this milestone's work.

### §7.9 Verdict

**M122 DONE — and with it, the chain is complete.**
One process, one engine, two listeners, one blank
tab, cross-visibility both ways, close from either
side stops the process. Every tally the parent ran
matches the builder's exactly (battery 1564/1584/
1564/52, cross-check 4837/47, regressions 138/138).
The Playwright hang is real, pre-existing, and
narrower than the builder wrote it — refined, not
dismissed. The remaining work is El's: the THREE
Testing efforts, whose trigger (chain finished, last
item combined server) is now met — the parent sends
that order to the Testing Veyra chat next.

## §8. Logs

- Builder logs: `~/workspace/m122-logs/`.
- Parent logs: `~/workspace/m122-logs-v/`.
- Gate log: `~/workspace/m122-logs/gate-combined.log`
  (13/13, exit 0).
- Drivers copied from `~/workspace/m121-logs-v/`, `L=`
  updated to `~/workspace/m122-logs` (full
  `m121-logs-v` match in sed), diff clean against the
  previous milestone's before the first run.
