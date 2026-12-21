# M141 PLAN — worker-listing flake investigation + BiDi event-forwarding fix

## §0. Summary

El ordered it 2026-11-25 08:56 WIB ("Lalu investigasi flake",
after M140 DONE): investigate the worker-listing flake —
3 occurrences (M129 parent regressions, M133 parent raw,
M139 builder's first fixed BiDi gate run: `no worker listed
after 10s (workers=0)`), plus a related transient in the
same family (M139 `raw-worker-realms-bidi`:
`realmDestroyed` never arrived in the gate's wait;
isolated re-run PASSED). The 2026-11-25 daily research
prepared it (`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-11-25-worker-realm-events.md`):
the leading hypothesis is **starvation-by-silence, not a
slow worker** — the BiDi server forwards events only as a
side effect of command processing, so a worker event born
after its triggering `evaluate` response can sit in the
channel until the next command arrives, and a silent poll
never triggers the next command.

One investigation milestone. The expected outcome is a
fix (the CDP-shaped forwarding arm, §2) proven by a
reproduction gate — but the investigation comes first:
reproduce on the old tree and measure the failure rate
BEFORE writing the fix. If the arm does not make the
reproduction green, the builder reports the evidence and
STOPS (no speculative further changes); the parent
adjudicates. A probe-only verdict is a legitimate outcome
if the evidence overturns the hypothesis.

## §1. Problem and evidence

### §1.1 The three occurrences (all BiDi; zero CDP)

| # | Where | Symptom |
|---|---|---|
| 1 | M129 parent regressions | `page.workers()` empty through the poll (5 s); worker itself ran fine; isolated re-run passed |
| 2 | M133 parent raw | same shape in `raw-worker-realms-bidi` |
| 3 | M139 builder's first fixed BiDi gate run | `no worker listed after 10s (workers=0)` — the M139 gate polls 10 s, not 5 s, and the listing still had not arrived; builder's first BiDi fixed run was 11/12 because of it |

Related transient (same family, different event):
M139 `raw-worker-realms-bidi` failed as-run on
`(realm-destroyed) destroyedSeen=false stillListed=false`
— the `realmDestroyed` event did not arrive in the gate's
wait; isolated re-run PASSED; did not recur in the
parent's M139 raw run.

The M139 raw instance is the discriminating evidence:
`getRealms` was already correct (worker no longer listed)
while the event never arrived. Registry correct + event
missing = the event was never SENT, not that the worker
was slow to be destroyed. Checks based on `getRealms`
never flake, because each poll iteration SENDS a command
— which also triggers the event drain.

### §1.2 The mechanism (parent-audited from the repo, 2026-11-25)

The BiDi per-connection loop
(`crates/veyra-bidi/src/server.rs:608`) has exactly TWO
`select!` arms: shutdown + `source.next()` (incoming
socket messages). There is NO `events_rx.recv()` arm and
no spawned forwarder (the only `spawn` in the file is the
listener + per-connection). Events move only in two
places:

- inside `pump_handle_text` (`server.rs:894`, biased
  select with an `events_rx.recv()` arm) — while a command
  is being processed;
- `drain_broadcast_events` (`server.rs:758`, called at
  `:671` and `:707`) — a `try_recv` loop AFTER a command
  completes.

Worker creation is async through the engine drain: the
`WorkerCreated`/`WorkerDestroyed` events
(`actor.rs:3122` / `:3136`, sent via the actor's
`broadcast::Sender<TargetEvent>`) are born AFTER the
`evaluate` response that triggered them. If the drain
finishes inside the evaluate pump's window, the event is
forwarded with the response; if the drain is late (under
load), the event sits in the broadcast channel until the
next command arrives. Both flaked gates poll LOCAL state
(`page.workers()` / a local events array) with ZERO BiDi
traffic for 5–10 s — so the poll duration is irrelevant:
lengthening it 5 s → 10 s did not cure the flake, because
nothing ever triggers the send.

The client side cannot compensate: puppeteer-core 25.18.1
(vendored) feeds `BidiPage.#workers` ONLY from
`workercreated` / `workerdestroyed` events
(`Page.js:170-177`, `workers()` at `:646-647`) and never
calls `script.getRealms` — zero occurrences in the whole
vendored `lib/` + `src/` (parent-verified by grep). One
dropped `realmCreated` = the worker is invisible to
`page.workers()` forever (until re-subscribe, which never
happens mid-session). A dropped `realmDestroyed` has no
re-fetch path at all.

### §1.3 Two corrections to the research note (parent audit)

1. **The production broadcast cap is 64, not 16.** The
   three `broadcast::channel::<TargetEvent>(16)` in
   `actor.rs` (:3964, :3999, :4066) are ALL inside
   `mod tests` (test fixtures). The production channel is
   the BiDi server's own 64-cap channel
   (`server.rs:386`), passed to `EngineActor::start` and
   stored as the actor's `events` sender (`actor.rs:921`,
   `:944-946`). `Lagged` therefore needs a >64-event burst
   while a receiver is stalled — much rarer than the note's
   framing. The PRIMARY hazard is starvation-by-silence;
   `Lagged` is secondary. Do NOT change the cap unless the
   reproduction measures `Lagged` (see §2.5).
2. **The fix is NOT a spawned forwarder task.** CDP has
   no separate task — it has an `events_rx.recv()` arm in
   the main loop's `select!`
   (`crates/veyra-devtools/src/server.rs:5660`,
   `run_connection`). A spawned task writing to the shared
   `SplitSink` would race the pump's sink writes: frames
   could interleave, and the M64 deferred-flush-first
   ordering plus the `browsingContext.create` events-first
   rule both assume single-writer ordering. The correct
   fix is the CDP shape: a third arm in the BiDi main
   loop's `select!`.

### §1.4 What is NOT the problem

- The M120 backfill is correct and unrelated: on
  `session.subscribe`, `dispatch.rs:318` backfills
  `script.realmCreated` for live workers when the session
  wants that event. The flake is about LIVE events not
  being sent while the client is silent, not about
  subscribe-time state. Do not touch the backfill.
- The worker itself is fine in every occurrence (it ran,
  it was destroyed, the registry was correct). Do not
  touch worker creation/destruction or the engine drain.
- CDP needs no change: `run_connection` already has the
  events arm, and zero CDP worker-listing flakes are
  recorded.

## §2. Design

### §2.1 The fix: a third arm in the BiDi main loop (CDP shape)

In `crates/veyra-bidi/src/server.rs`, in the per-connection
loop (`:608`), add a third `select!` arm mirroring CDP's
`run_connection` (`veyra-devtools/src/server.rs:5660`):

```rust
event = events_rx.recv() => {
    match event {
        Ok(event) => {
            let bidi_events =
                target_event_to_bidi_events(state, &session, &event);
            for ev in bidi_events {
                if sink.send(Message::Text(ev.to_text().into())).await.is_err() {
                    break; // same failure handling as the drain path
                }
            }
        }
        Err(broadcast::error::RecvError::Lagged(_)) => {
            // Same as CDP: the client can re-fetch state via
            // `getTree` / `getRealms`. Count it (see §2.5).
        }
        Err(broadcast::error::RecvError::Closed) => break,
    }
}
```

Details the builder must get right:

- **Reuse the drain path's mapping exactly:**
  `target_event_to_bidi_events(state, &session, &event)`
  (`dispatch.rs:3449`) — same session filter, same
  conversion. No new mapping, no new event construction.
- **This compiles because CDP already does it.** CDP's
  `run_connection` passes `&mut events_rx` into
  `conn.handle_message(...)` inside the `msg` arm AND has
  the `events_rx.recv()` arm in the same `select!`. Copy
  that shape verbatim; do not restructure the loop to
  work around a borrow problem that CDP proves does not
  exist.
- **Race-free by construction.** The loop arm and the
  pump never run concurrently: the pump is awaited inside
  the `msg` arm, and the events arm only fires while the
  loop is idle (no command in flight). While a command is
  being pumped, the pump's biased select owns the
  receiver and handles events with its deferred/blocked
  logic. The new arm cannot overtake a command response:
  responses are only sent from the `msg` arm.
- **Keep the drain calls** (`:671`, `:707`). They catch
  events born during a pump that the pump did not consume
  (stragglers). With the arm in place they become mostly
  a no-op; removing them would lose that coverage.
- **Keep the pump untouched.** Its biased select, the
  deferred-events queue, the M64 deferred-flush-first
  ordering, and the `browsingContext.create` events-first
  rule all stay exactly as they are.
- **Update the stale comment** at `:589-592` ("the
  actor's events ... are drained AFTER each command's
  response") — events are now ALSO forwarded live while
  idle. The comment must describe the new behavior, or
  the next reader will re-introduce the bug.
- **Failure handling mirrors the drain path:** a
  `sink.send` error breaks the connection loop the same
  way the existing paths do (check what `:671`/`:707`
  do on `failed` and match it — do not invent a new
  failure mode).

### §2.2 Reproduction FIRST (before any fix)

The builder MUST reproduce the flake on the UNMODIFIED
tree and measure its rate BEFORE writing the fix. A fix
without a reproduction is unverified. Steps:

1. Write the reproduction gate (§4) and run it 10× on
   the unmodified tree. Record per-run pass/fail.
2. If plain cycles do not fail on the old tree, add load
   (see §4.2) and re-measure. Report which shape fails
   and at what rate. If NOTHING fails after the load
   variants, STOP and report the evidence — the
   hypothesis may be wrong, and a fix built on an
   unreproduced bug is speculation.
3. Only then write the fix (§2.1), and re-run the same
   10× measurement on the fixed tree. The fix is proven
   iff the fixed tree is 10/10 AND the old tree was
   measurably below 10/10.

### §2.3 What the fix must NOT do

- No spawned task writing to the sink (§1.3.2).
- No change to the pump, the deferred queue, M64
  ordering, or the events-first rule.
- No change to the M120 backfill.
- No change to CDP.
- No cap change (§2.5).
- No `getRealms` polling inside the gate as a crutch:
  the gate must prove the EVENT arrives, not work around
  its absence. (Polling `getRealms` as the assertion
  would pass on the old tree and mask the bug.)

### §2.4 The gate must not become a traffic crutch

The reproduction gate polls with ZERO BiDi traffic
during the wait — that is the whole point. The gate must
NOT "fix" itself by sending a periodic keep-alive command
while polling (that would trigger the drain and hide the
bug). If the builder is tempted to add traffic to make
the gate pass, that is the bug talking, not the fix.

### §2.5 `Lagged`: measure, do not assume

The new arm's `Lagged` branch mirrors CDP (skip; the
client re-fetches). But realms have no re-fetch in
Puppeteer (§1.2), so a `Lagged` realm event is still a
permanent loss. The builder adds a cheap counter for
`Lagged` occurrences on the BiDi connection path (a log
line is enough — e.g. `eprintln!` behind the existing
server logging, or a counter the gate can read; do NOT
build a metrics system) and reports the count across the
reproduction runs. If `Lagged` is ZERO across all runs,
the cap stays 64 and the investigation says so on the
record. If `Lagged` is observed, the builder reports the
count and the circumstances and STOPS — the parent
decides whether a cap raise (or anything else) is a
follow-up. The cap is not changed on speculation.

## §3. Implementation

1. **Reproduce (§2.2):** write the gate (§4), run 10× on
   the unmodified tree (builds first: `cargo build
   --offline` debug + release — gate scripts do NOT
   rebuild the binary). Measure and record the rate; add
   load if needed (§4.2).
2. **Fix (§2.1):** the third arm in `server.rs`, the
   comment update at `:589-592`, the `Lagged` counter
   (§2.5). No other file.
3. **Verify the fix:** the same 10× measurement on the
   fixed tree; the new gate 10/10; `raw-worker-realms-bidi`
   5× on the fixed tree (stability evidence, §4.3).
4. **Suites:** battery (expect +0/+0/+0/+0 — verify, do
   not assume), regressions (172 → **173**, the new gate
   joins the globs), raw 16/16, Gate 3 23/23, probes 11/11
   both, old probe 3/3, jscompat 78/0/0 both. Builds
   debug + release exit 0, warnings = the same 3
   pre-existing (`bindings.rs:921`, `:942`,
   `observer.rs:215`).
5. **Docs by the builder:** eval doc
   `docs/WORKER_REALM_FLAKE_EVALUATION.md` (§§0–6, 8;
   §7 EMPTY for the parent), with the reproduction rates
   (old tree vs fixed tree), the `Lagged` counts, and the
   §1.3 corrections recorded. No COMPATIBILITY / ED /
   ARCH / ROADMAP / MEMORY / GOAL edits (parent wrap-up).

## §4. Gates

New script (permanent regression):
`crates/veyra-bidi/tests/client/
puppeteer-worker-silence-bidi.mjs`. Fixture: a page
served from the main origin; the worker is created from
an inline `Blob` URL or a same-origin worker script (use
whichever the M120 gate already uses — do not invent a
new worker-serving shape if the M120 fixture works).

**Check 1 — `realmCreated` under silence:** `page.evaluate`
creates ONE worker (`new Worker(...)`); then poll
`page.workers()` locally, 100×100 ms (10 s), sending ZERO
BiDi commands during the wait (no `evaluate`, no
`getRealms`, no traffic of any kind — local `setTimeout`
only). Assert `page.workers().length === 1`. Then assert
the worker actually runs (`worker.evaluate(() => 1+1) === 2`
— AFTER the wait, so the traffic does not contaminate
the measurement).

**Check 2 — `realmDestroyed` under silence:** terminate
the worker (`page.evaluate(() => window.__w.terminate())`
— this evaluate is the trigger, not the poll); then poll
`page.workers()` locally, 50×100 ms (5 s), ZERO BiDi
traffic during the wait. Assert `page.workers().length
=== 0`.

**Cycles:** each check runs the create/destroy cycle **5
times** inside one script run (fresh worker per cycle);
a check passes only if ALL 5 cycles pass. Rationale: a
single cycle is a 1-in-3 flake; 5 independent cycles
raise the per-run hit rate on the old tree.

**Negctl = a RATE, not a single number.** Run the script
**10×** on the unmodified tree and record per-run
pass/fail for each check. The expectation is an
intermittent failure rate (the old tree is measurably
below 10/10 — the exact rate is whatever is measured;
report it, do not predict it). A single 0/2 negctl would
be dishonest for an intermittent bug. On the fixed tree
the script must be **10/10** (both checks, all 10 runs).

### §4.2 Load knob (only if plain cycles do not fail)

If 10 plain runs pass 10/10 on the old tree (the drain
always finishes inside the pump window when the machine
is idle), add load to delay the drain past the pump
window. Try in order, report which one was needed:

- (a) a second tab on the same server running a busy
  timer loop (`setInterval` with real work) while the
  cycles run;
- (b) run the script while a CPU-busy process runs beside
  it (e.g. a `cargo test` build in another directory —
  never beside a battery or a gate run);
- (c) more workers per cycle (5 workers created in one
  evaluate, then all 5 must appear).

Do NOT lengthen the poll (5→10 s was already tried and
failed). Do NOT add traffic during the wait (§2.4).

### §4.3 Raw stability evidence

Run `raw-worker-realms-bidi.mjs` **5×** on the unmodified
tree and **5×** on the fixed tree (sequential, `node`
directly — it is not in the regression globs' count).
Report per-run pass/fail. The fixed tree must be 5/5;
the old tree's rate is whatever is measured (the M139
instance was a 1-in-N transient, so 5/5 on the old tree
would not disprove the hypothesis — the gate in §4 is
the discriminating evidence, not the raw run).

## §5. Non-goals (explicit)

- No CDP change. No pump change. No backfill change.
- No cap change unless `Lagged` is measured (§2.5).
- No Puppeteer-side change (the vendored client is the
  test's tool, not the product).
- No worker creation/destruction or engine-drain change.
- No new engine tests (the fix is a server-loop arm;
  the gate is the test). If the builder finds a
  unit-testable seam, it may add one — but the battery
  delta must still be reported exactly, and a unit test
  is NOT a substitute for the gate.
- No `getRealms` polling in the gate (§2.3).

## §6. Expected tallies

- New gate: old tree intermittent (measured rate, §4);
  fixed tree **10/10 runs** (both checks, 5 cycles each).
- Raw `raw-worker-realms-bidi`: fixed tree **5/5**.
- Battery delta **+0/+0/+0/+0** (verify, do not assume);
  TND 73/47 (same set); fuzz 2000/2000; M11 ✓✓;
  cross-check 5183/47.
- Regressions **173/173** (+1 = the new gate script).
- Raw 16/16; Gate 3 23/23; probes 11/11 both; old probe
  3/3; jscompat 78/0/0 both.
- Builds debug + release exit 0, 3 warnings pre-existing.

## §7. Parent verification

[Parent fills in.]

## §8. Logs

All under `~/workspace/m141-logs/` (drivers copied from
`~/workspace/m140-logs-v/`, `L=` updated in all four,
diff vs M140 = ONLY the `L=` line in each):

- `build-debug.log`, `build-release.log` (pre-reproduction
  builds, unmodified tree, exit 0, 3 warnings).
- `build-debug-fixed.log`, `build-release-fixed.log`
  (final-tree builds, exit 0, 3 warnings).
- `silence-negctl-run{01..10}.log` — 10 old-tree runs of
  the new gate.
- `silence-fixed-run{01..10}.log` — 10 fixed-tree runs.
- `raw-worker-realms-negctl-run{1..5}.log`,
  `raw-worker-realms-fixed-run{1..5}.log`.
- `battery-driver.log`, `battery-progress.txt`,
  `battery-default.log`, `battery-realtext.log`,
  `battery-nodefault.log`, `battery-stub.log`,
  `battery-true-nodefault.log`, `fuzz.log`,
  `battery-m11-style.log`, `battery-m11-geometry.log`.
- `regressions-driver.log`, `reg-*.log` (173).
- `raw-driver.log`, `raw-*.log`.
- `gate3-driver.log`.
- `probe-bidi.log`, `probe-cdp.log`, `probe-old.log`.
- `jscompat-bidi.log`, `jscompat-cdp.log`.
