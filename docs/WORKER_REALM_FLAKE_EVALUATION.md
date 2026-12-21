# WORKER REALM FLAKE EVALUATION — M141: worker-listing flake investigation + BiDi event-forwarding fix

## §0. Summary

El ordered it 2026-11-25 08:56 WIB ("Lalu investigasi flake", after M140 DONE): investigate the
worker-listing flake — 3 occurrences, all BiDi, zero CDP — and fix it if the evidence supports a fix.

**Verdict of the investigation: the hypothesis was right, and the fix is proven.** The flake is
**starvation-by-silence, not a slow worker**: the BiDi per-connection loop forwarded broadcast events
only as a side effect of command processing, so a worker event born on an engine idle tick sat in the
channel until the next command arrived, and a silently polling client never saw it.

- Reproduction on the **unmodified tree, timer trigger (§4.1): 0/10 runs** — check 1 FAIL 10/10,
  check 2 FAIL 10/10, diagnostic `stuckEventRecoveredByTraffic=true` in **50/50 cycles**. Deterministic.
- Fix: **one third `select!` arm in the BiDi connection loop** (`crates/veyra-bidi/src/server.rs:759`),
  CDP shape, plus a `Lagged` tripwire counter. No pump change, no backfill change, no cap change.
- Fixed tree: **10/10 runs** (both checks, 5 cycles each), appear/gone ~100 ms. Raw `raw-worker-realms-bidi`
  fixed 5/5 (old tree 5/5, as the plan anticipated — it exercises the fast path).
- **`Lagged` measured ZERO across all runs** — the cap stays 64 (§2.5).
- Battery delta **+0/+0/+0/+0** (1675/1695/1675/65 effective; default 1674/1 as-run, known `m12` flake,
  isolated 1/1 PASS); TND 73/47, identical set to M140; fuzz 2000/2000; M11 ✓✓; cross-check 5183/47.
  Regressions **173/173 effective** (172 as-run + known Wikipedia 10 s goto flake, proof goto 10,725 ms);
  raw 16/16; Gate 3 23/23; probes 11/11 both; old probe 3/3 effective; jscompat 78/0/0 both.

## §1. Problem and evidence

### §1.1 The three occurrences (all BiDi; zero CDP)

| # | Where | Symptom |
|---|---|---|
| 1 | M129 parent regressions | `page.workers()` empty through 5 s poll; worker ran fine; isolated re-run passed |
| 2 | M133 parent raw | Same shape in `raw-worker-realms-bidi` |
| 3 | M139 builder's first fixed BiDi gate run | `no worker listed after 10s (workers=0)` — gate polled 10 s, still not arrived; first BiDi fixed run 11/12 because of it |

Related transient in the same family: M139 `raw-worker-realms-bidi` failed as-run on
`(realm-destroyed) destroyedSeen=false stillListed=false` — `realmDestroyed` never arrived in the
gate's wait; isolated re-run PASSED; did not recur in the parent's M139 raw run.

Discriminating evidence (from the M139 raw instance): `getRealms` was already correct (worker
deregistered) while the event never arrived — registry right + event missing = the event was never
sent, not a slow worker. `getRealms`-based checks never flake, because each poll iteration sends a
command, which also drains events.

### §1.2 The mechanism (parent-audited from the repo, 2026-11-25)

The BiDi per-connection loop (`crates/veyra-bidi/src/server.rs:608`, before the fix) had exactly TWO
`select!` arms: shutdown + `source.next()` (incoming WS messages). **No `events_rx.recv()` arm, no
spawned forwarder.** Events moved only inside `pump_handle_text` (`server.rs:894`, biased select with
an `events_rx.recv()` arm) while a command was processed, and `drain_broadcast_events` (`server.rs:758`,
called at :671 and :707) after a command completed. Worker creation is async via engine drain:
`WorkerCreated` / `WorkerDestroyed` (`actor.rs:3122` / `:3136`) are born AFTER the triggering `evaluate`
response; if the drain is late (under load) the event sits in the broadcast channel until the next
command. Both flaked gates polled LOCAL state with ZERO BiDi traffic for 5–10 s — poll duration
irrelevant (5 → 10 s did not cure it).

Puppeteer-core 25.18.1 (vendored) feeds `BidiPage.#workers` ONLY from `workercreated` /
`workerdestroyed` events (`Page.js:170-177`, `workers()`:646-647) and NEVER calls `script.getRealms`
(zero occurrences in vendored `lib/` + `src/`, parent-verified by grep) — one dropped `realmCreated` =
worker invisible forever; dropped `realmDestroyed` has no re-fetch path.

### §1.3 Two corrections to the research note (parent audit)

1. **Production broadcast cap is 64, not 16.** The three `broadcast::channel::<TargetEvent>(16)` in
   `actor.rs` (:3964, :3999, :4066) are ALL inside `mod tests`. The production channel is the BiDi
   server's own 64-cap (`server.rs:386`), passed to `EngineActor::start`, stored as the actor's `events`
   sender (`actor.rs:921`, `:944-946`). `Lagged` needs a >64-event burst — a secondary hazard. The cap
   was NOT changed unless the reproduction measured `Lagged`. It did not (§2.5).
2. **The fix is NOT a spawned forwarder task.** CDP has no separate task — it has an `events_rx.recv()`
   arm in its main loop's `select!` (`crates/veyra-devtools/src/server.rs:5660`, `run_connection`). A
   spawned task writing to the shared `SplitSink` would race the pump's sink writes and break the M64
   deferred-flush-first ordering + the `browsingContext.create` events-first rule. The correct fix is a
   third arm in the BiDi main loop's `select!`, CDP shape. That is what was built (§3).

### §1.4 What is NOT the problem

M120 backfill is correct and unrelated (`dispatch.rs:318` backfills `script.realmCreated` on
`session.subscribe`); the worker itself was fine in every occurrence; CDP needs no change (it already
has the events arm). Firefox comparator: Bug 1788757 (backfill, open 4 years), 1936770 (worker
realmCreated, fixed FF149), 2016096 — Veyra's M120 backfill is ahead but does not help this flake
(live-event problem, not subscribe). The fix does not touch the pump, the backfill, or the worker/drain
machinery.

## §2. Design

### §2.1 The fix: a third arm in the BiDi main loop (CDP shape)

In `crates/veyra-bidi/src/server.rs`, in the per-connection loop (before the fix at :608):

```rust
event = events_rx.recv() => {
    match event {
        Ok(event) => {
            let mut failed = false;
            for ev in target_event_to_bidi_events(&state, &session, &event) {
                if sink.send(Message::Text(ev.to_text().into())).await.is_err() {
                    failed = true;
                    break;
                }
            }
            if failed { break; }
        }
        Err(broadcast::error::RecvError::Lagged(skipped)) => {
            let n = LAGGED_EVENTS.fetch_add(1, Ordering::Relaxed) + 1;
            eprintln!("[m141] BiDi connection lagged, skipped {skipped} events (total {n})");
        }
        Err(broadcast::error::RecvError::Closed) => break,
    }
}
```

Same mapping as the drain path (`target_event_to_bidi_events`), same session filter, no new event
construction. Failure handling mirrors the drain path (sink error → break loop). The arm and the pump
never race: the pump owns the receiver while a command runs (the arm only fires while the loop is idle
in `select!`). A live event cannot overtake a response: responses are only sent from the `msg` arm.
The drain calls (:671, :707) and the pump are untouched — biased select, deferred queue, M64 ordering,
and the events-first rule are preserved.

### §2.2 Reproduction FIRST (before any fix)

Per the plan, the gate was written and run on the **unmodified tree first** (builds exit 0, 3 warnings),
and the fix was written only after the timer trigger reproduced deterministically (§4.1). If nothing
had reproduced, the milestone would have stopped with the evidence and no fix. If the arm had not
made the reproduction 10/10, the milestone would have stopped with the evidence and no speculative
further changes. Neither stop condition fired.

### §2.3 What the fix must NOT do

No CDP change (already has the arm). No pump change. No backfill change. No cap change unless `Lagged`
is measured (it was not — §2.5). No Puppeteer-side change. No worker/drain change. No new engine tests
(the gate is the test). No `getRealms` polling in the gate.

### §2.4 The gate must not become a traffic crutch

The gate (`crates/veyra-bidi/tests/client/puppeteer-worker-silence-bidi.mjs`, 256 lines) polls
`page.workers()` LOCALLY (100×100 ms = 10 s for create, 50×100 ms = 5 s for destroy) with ZERO BiDi
traffic during the wait. It must NOT poll `getRealms` or send keep-alive traffic during the wait —
that would trigger the drain and hide the bug. Each check runs 5 create/destroy cycles and passes only
if ALL 5 pass. The negative control is a RATE (10 runs), not a single number. The gate's fixture is the
same shape as the M120 gate (`/page` blank, `/w.js` marks `__mark=42` + echo).

After the verdict, the gate runs ONE dummy `page.evaluate(() => 1)` (traffic) + 200 ms sleep and
re-reads: if the worker appears only now, it was alive all along and only the event was stuck — the
M139 raw discriminator, built into the gate as `stuckEventRecoveredByTraffic`.

### §2.5 `Lagged`: measure, do not assume

The new arm has a tripwire: on `Lagged(skipped)` it increments the process-wide static
`LAGGED_EVENTS` and prints `[m141] BiDi connection lagged, skipped {skipped} events (total {n})` on
stderr. There is no metrics system in the codebase, so the counter + `eprintln!` is the tripwire.

**Measured: ZERO.** No `[m141]` line appeared in any captured server stderr across the 10 fixed-tree
runs (nor in any other run). The gate gained an `M141_SERVER_LOG` env var: when set, the server's
stderr is mirrored to that file (the only way to verify the tripwire never fired). The files were not
created in the 10 fixed runs — because the server emits NOTHING on stderr at all: verified directly by
running the server for 5 s (`timeout 5 ./target/debug/veyra bidi --port 0`), which produced 0 bytes on
stderr. File absence therefore means "no stderr output at all", which implies "no `Lagged` line" — the
mirror hook is the same `data` handler that accumulates `serverErr` (proven path). **The cap stays 64.**
The tripwire stays in the code for future diagnosis.

## §3. Implementation

Files changed: `crates/veyra-bidi/src/server.rs` ONLY (plus the gate script).

| Change | Location | What |
|---|---|---|
| Module-doc paragraph | `server.rs:25-38` | M141 live-forwarding while idle, mirroring CDP; arm + pump never race; live event cannot overtake a response |
| `LAGGED_EVENTS` static | `server.rs:106-112` | `static LAGGED_EVENTS: AtomicU64 = AtomicU64::new(0)` + comment (tripwire for a >64-event burst) |
| Comment at receiver creation | `server.rs:609-612` | Events now ALSO forwarded live while idle, not only drained after each command's response |
| **Third `select!` arm** | `server.rs:759-803` | `event = events_rx.recv()` arm (§2.1), incl. `Lagged` tripwire and `Closed => break` |

Untouched, by design: the pump (`pump_handle_text`, its own `events_rx.recv()` arm at :963 — still the
only receiver while a command runs), both `drain_broadcast_events` calls, the M120 backfill, the 64-cap
channel, and all of CDP.

The gate script gained `M141_SERVER_LOG` (`puppeteer-worker-silence-bidi.mjs:103-109`): when set, the
server's stderr is mirrored to that file via `fs.appendFileSync` in the `data` handler.

## §4. Gates

New permanent gate: `crates/veyra-bidi/tests/client/puppeteer-worker-silence-bidi.mjs`.

- Check 1 `realmCreated-under-silence`: worker created by `setTimeout(..., 50)` inside the page; the
  evaluate only schedules the timer and returns, so Create is born on an engine idle tick ~50 ms later,
  AFTER the post-command drain, while the server is idle. Poll `page.workers()` locally 100×100 ms
  (10 s), zero traffic, assert length 1; then the worker evaluates `1+1===2` AFTER the wait.
- Check 2 `realmDestroyed-under-silence`: terminate via `setTimeout(..., 50)`; poll locally 50×100 ms
  (5 s), zero traffic, assert length 0.
- One fresh page per cycle (required: on the old tree a destroyed worker stays listed, so reusing the
  page leaks a stale entry into the next cycle's appear poll — the poll would "succeed" instantly with
  a dead worker, and evaluating in it throws `Protocol error (script.callFunction): invalid argument
  target.realm is not a registered Veyra realm: "realm-worker-1"` — observed in the first timer smoke
  run; the worker-evaluate is wrapped in try/catch to record, not crash the gate).

### §4.1 Reproduction — PROVEN on the unmodified tree

What did NOT reproduce (all on the unmodified tree; honest dead ends, recorded in the gate's comments):

- **(a) Plain direct-create cycles: 10/10 PASS** (`silence-negctl-plain-run{01..10}.log`), appearWaits
  ~100–101 ms. The event is already in the channel before the post-command drain — the Create drain
  (incl. the worker-script fetch) runs inside `after_js_for_in_realm`, inside the evaluate's own engine
  processing. The direct-create shape cannot starve.
- **(b) Busy-tab load (§4.2a)**: a second tab saturating the timer loop (`setInterval`, 2,000,000×
  `Math.sqrt`). Run 01 PASS; run 02 took ~4 min and was killed. Evaluate and its drain stay serialized
  on the engine thread, so timer load delays both together. Abandoned as too slow + non-reproducing.
  Logs: `silence-negctl-busy-run01.log` (PASS), run02 (0 bytes, killed).
- **(c) 100 ms fixture delay on `/w.js`**: smoke PASS — the fetch happened inside the evaluate window.

What DID reproduce — **timer trigger** (worker created/destroyed by `setTimeout(..., 50)` in the page):

- **Timer smoke run (unmodified tree): exit 1.** Check 1 FAIL, `appearWaits=[10033,10031,10036,10031,10027]`,
  runs all false, `createdEvents=5`; check 2 FAIL, `goneWaits=[5018,5018,5016,5014,5015]`,
  `destroyedEvents=4`; diagnostic `stuckEventRecoveredByTraffic=true` in ALL 5 cycles.
- **Negctl 10× (unmodified tree, `silence-negctl-run01..10.log`): ALL 10 runs exit 1; check 1 FAIL 10/10;
  check 2 FAIL 10/10; diagnostic true 50/50 cycles, false 0/50.** A service restart interrupted the tally
  check mid-way (driver log survived: `ALLDONE`, 10 runs complete, node/veyra stopped after) — §8.1.
- **Fixed tree 10× (`silence-fixed-run01..10.log`): ALL 10 runs exit 0; check 1 PASS 10/10; check 2 PASS
  10/10.** appearWaits ~99–101 ms (e.g. run 01 `[99,101,101,100,100]`, run 10 `[101,99,100,101,100]`);
  goneWaits ~99–102 ms (run 01 `[101,102,101,101,100]`, run 10 `[99,100,100,100,100]`). All 10 runs
  completed in under 2 minutes (vs ~13 min for the negctl — the waits no longer time out).
- Restoration check after the §5.2 revert-restore: one more fixed gate run, exit 0, both checks PASS
  (appear `[101,101,100,100,100]`, gone `[101,100,100,100,100]`).

### §4.2 Load knob (only if plain cycles do not fail)

Plain cycles did not fail (§4.1a), so the load knob was tried per the plan: busy-tab load (§4.2a) did not
reproduce either (run 01 PASS, run 02 killed after ~4 min). The timer trigger (§4.1) is what reproduced
— it is not a load knob but a timing shape: the event must be born AFTER the triggering command's
response, on an engine idle tick. No further load was needed.

### §4.3 Raw stability evidence

`raw-worker-realms-bidi.mjs`, 5× per tree (plan §4.3):

- Unmodified tree (`raw-worker-realms-negctl-run{1..5}.log`): **5/5, exit 0 each, `"ok":true` ×5**.
  As the plan anticipated, 5/5 on the old tree does not disprove the hypothesis — the raw gate creates
  and terminates the worker by direct evaluate (the fast path: the event is already in the channel
  before the post-command drain, §4.1a). Its M139 failure was a rare deschedule, not the deterministic
  starvation the timer trigger exposes.
- Fixed tree (`raw-worker-realms-fixed-run{1..5}.log`): **5/5, exit 0 each.**

Order note (§5.2): the old-tree raw runs were done AFTER the fix was written, via a revert-restore of
`server.rs` — the evidence is preserved and the restoration is diff-verified.

## §5. Deviations and follow-ups

### §5.1 One-character compile error after the fix (E0308)

The first fixed build failed: `cargo build --offline` debug exit **101**, release exit **101**;
`error[E0308]: mismatched types` at `server.rs:777:63` — `target_event_to_bidi_events(state, ...)`
expected `&Arc<ServerState>`, found `Arc<ServerState>` (the drain path at :833 passes `state` where the
local binding is already `&Arc`; in the new arm the binding is the owned `Arc`). Compiler help:
`target_event_to_bidi_events(&state, ...)`. Fixed by changing `state` → `&state` at :777. Both builds
then exit 0. Warnings still the same 3 pre-existing (`bindings.rs:921`, `:942`, `observer.rs:215`).

### §5.2 Raw old-tree runs used a revert-restore (plan order deviation)

The plan's §4.3 (raw 5× on the unmodified tree) was reached only after the fix had been written and
the fixed 10× runs done. Instead of skipping it, the fix was temporarily reverted: the fixed
`server.rs` was saved to `~/workspace/m141-logs/server-fixed.rs`, the four M141 edits were reverted by
exact reverse edits (diff vs the saved file = ONLY the M141 additions; `grep -c LAGGED_EVENTS|M141` =
0), the old tree was rebuilt (debug exit 0, 3 warnings) and the raw 5× run, then the fixed file was
restored by copy (`diff` empty — RESTORED IDENTICAL), both binaries rebuilt (exit 0, 3 warnings each),
and the restoration confirmed by one more fixed gate run (exit 0, §4.1). No hand re-typing of the fix.

### §5.3 Service restart interrupted the negctl tally check

During the 10× negctl tally check a service restart hit the VM (the latest in the ~48-restart series).
The driver log survived with `ALLDONE` and all 10 runs complete; node/veyra were stopped after. No run
was re-tallied from partial data — all 10 `silence-negctl-run*.log` files were read in full afterwards.

### §5.4 Follow-ups (carried, NOT built here)

None new from this milestone. The flake is closed by the fix + gate. The `Lagged` tripwire stays in
the code as a diagnostic; if it ever fires in a future run, the cap (64) and the burst circumstances
are a follow-up for the parent to decide — do not change the cap on speculation. All previously
recorded follow-ups (CORS Tier 2, Authorization strip on cross-origin redirect, 303→GET, etc.) are
unchanged by this milestone.

## §6. Tallies (builder)

Logs under `~/workspace/m141-logs/` (drivers copied from `~/workspace/m140-logs-v/`, `L=` updated in
all four, diff vs M140 = ONLY the `L=` line in each).

- **Builds**: pre-reproduction debug+release exit 0 (3 warnings); fixed debug+release exit 0 (3 warnings,
  same sites). One failed fixed build in between (§5.1, E0308, one-character fix).
- **New gate** `puppeteer-worker-silence-bidi.mjs`: old tree **0/10 runs** (both checks FAIL 10/10,
  diagnostic true 50/50); fixed tree **10/10 runs** (both checks PASS, 5 cycles each).
- **Raw worker-realms**: old tree 5/5, fixed tree 5/5.
- **Battery**: default 1674/1 as-run (known `m12_probe_layouts_stay_out_of_phases` flake, isolated
  re-run 1/1 PASS → **1675 effective**); realtext **1695/0**; nodefault **1675/0**; stub **65/0**;
  TND **73/47**, failed set diff-verified **IDENTICAL to M140**; fuzz **2000/2000**, slowest 12,742 µs
  (#0); M11 ✓✓ (style + geometry); cross-check **5183/47**. Delta vs M140: **+0/+0/+0/+0**.
- **Regressions**: **173/173 effective**. As-run 172/173: the one failure is `playwright-wikipedia.mjs`,
  the known DEBUG 10 s goto flake (`page.goto: Timeout 10000ms exceeded`). Proof (copy in client dir,
  `10_000`→`30_000` in 4 places + release binary, diff-verified timeout-only, copy deleted): exit 0,
  goto **10,725 ms**, title "Internet - Wikipedia", bodyChars **146,819**. The new silence gate passed
  inside the regressions run (`reg-bidi-puppeteer-worker-silence-bidi.mjs.log`, both checks PASS,
  appear/gone ~100 ms).
- **Raw**: **16/16** (incl. `raw-worker-realms-bidi`).
- **Gate 3**: **23/23**.
- **Probes**: BiDi exit 0, 11× `firstFailure: null`; CDP exit 0, 11× `"firstFailure":null`. **11/11 both.**
- **Old probe**: as-run 2/3 (Wikipedia 10 s goto timeout, same known flake). Proof (copy in client dir,
  `10_000`→`30_000` in 4 places + debug→release binary, diff-verified, copy deleted): exit 0, 3×
  `"firstFailure":null`, Wikipedia goto **6,411 ms**. **3/3 effective.**
- **jscompat**: BiDi `{"ok":true,"passed":78,"failed":[],"deferred":[]}`; CDP same. **78/0/0 both.**
- **`Lagged`**: **0** across all runs (§2.5). Cap stays 64.

## §7. Parent verification

Parent read eval §§0–6, 8, the builder's logs, and the code; ran its own builds, gate runs,
battery, regressions, raw, Gate 3, probes, and jscompat from `~/workspace/m141-logs-v/`
(drivers copied from `~/workspace/m141-logs/`, `L=` updated in all four, diff vs the builder's =
ONLY the `L=` line in each). **Verdict: CONFIRMED — the hypothesis, the fix, and every tally.**

### 7.1 Code read (own)

- The third `select!` arm is at `crates/veyra-bidi/src/server.rs:759-803`, exactly as §3 describes:
  `event = events_rx.recv()`, CDP shape, mapping via
  `target_event_to_bidi_events(&state, &session, &event)` — `&state`, i.e. the §5.1 E0308 fix is
  in the tree — same session filter as the drain path, sink error → `break`,
  `Lagged(skipped)` → counter + `[m141] BiDi connection lagged…` eprintln, `Closed` → `break`.
  The comment block states the race-freedom argument (pump owns the receiver while a command runs;
  responses only from the `msg` arm). The arm uses the same mapping and filter as the drain path and
  sends only through the same sink — no new event construction, no new shared state.
- `LAGGED_EVENTS` static at `server.rs:106-112`; receiver-creation comment at `:609-612` (was the
  stale "drained AFTER each command's response" text).
- **Restore check**: `diff ~/workspace/m141-logs/server-fixed.rs crates/veyra-bidi/src/server.rs` →
  empty. The tree the parent verified is byte-identical to the builder's saved fixed file (§5.2).
- Scope checks (own greps): broadcast cap is **64** at `server.rs:406`
  (`broadcast::channel::<TargetEvent>(64)`); the pump's own `events_rx.recv()` arm is intact at
  `:963`; both `drain_broadcast_events` calls are kept (`:693`, `:729`, fn at `:824`); zero
  `m141`/`M141` mentions anywhere outside `crates/veyra-bidi` — CDP, core, js, engine-api untouched.
  `server.rs` is the only file changed, plus the gate script.

### 7.2 Negctl logs read in full (own)

- **10/10 `"ok":false`** (`silence-negctl-run{01..10}.log`). Run 01: both checks FAIL,
  appearWaits `[10034,10034,10033,10030,10030]` (full 10 s timeouts), goneWaits
  `[5018,5017,5016,5015,5013]` (full 5 s timeouts). The diagnostic
  `stuckEventRecoveredByTraffic":true` occurs **50×, false 0×** across all 10 runs (counted with
  `grep -o`, per-occurrence, not per-line).
- Cycle-1 detail in run 01: `createdEvents=0` at appear-poll time, summary `createdEvents=5` — the
  events arrived only after the diagnostic traffic. That is the starvation signature, and the
  discriminator rules out a broken worker: the worker was alive all along, only the event was stuck.
- Fixed logs: **10/10 `"ok":true`**; run 01 appear `[99,101,101,100,100]`, gone
  `[101,102,101,101,100]`. The parent did not re-run the old-tree negctl (the revert-restore dance
  was the builder's; §7.4), but re-tallied all 10 + 10 logs independently from the complete files.

### 7.3 Own runs (parent, `~/workspace/m141-logs-v/`)

- **Builds**: debug exit 0, release exit 0; 3 warnings at the same sites as M140
  (`bindings.rs:921`, `:942`, `observer.rs:215`).
- **New silence gate, own runs: 3/3 exit 0**, both checks PASS, appear/gone ~99–133 ms
  (`silence-own-run{01..03}.log`).
- **Battery effective 1675/1695/1675/65**: default 1675/0 as-run; realtext **1694/1 as-run** — the one
  failure is `measurer_counters_add_up`, the known timing flake (counters double-count assertion),
  isolated re-run 1/1 PASS (`measurer-isolated.log`) → **1695 effective**; nodefault 1675/0; stub
  65/0. TND **73/47**, failed set diff-verified **IDENTICAL to M140**. Fuzz **2000/2000**, slowest
  13,016 µs (#0). M11 ✓✓. Cross-check **5183/47**. **Delta vs M140: +0/+0/+0/+0.**
- **Regressions 173/173 effective**: as-run 172/1 (`playwright-wikipedia.mjs`, the known DEBUG 10 s
  goto flake). Proof (copy in client dir, `10_000`→`30_000` in 4 places + release binary,
  diff-verified timeout-only, copy deleted): exit 0, goto **5,413 ms**, title "Internet -
  Wikipedia", bodyChars **146,795**. The new silence gate passed inside the run (both checks PASS,
  appear/gone ~100 ms).
- **Raw 16/16. Gate 3 23/23. Probes 11/11 both** (BiDi 11× `firstFailure: null`; CDP 11×
  `"firstFailure":null`). **Old probe 3/3 effective** (as-run 2/3, Wikipedia 10 s goto timeout;
  proof: 3× `"firstFailure":null`, Wikipedia `firstFailure: null`). **jscompat 78/0/0 both.**
- **`Lagged`: 0.** No `[m141]` line in any builder or parent log; no `M141_SERVER_LOG` file was
  created in either tree — the server emits no stderr at all on these runs, so the mirror hook is
  untested by observation but the tripwire code path is the same `data` handler that accumulates
  `serverErr`. Cap stays 64.

### 7.4 Deviations adjudicated

- **§5.1 (E0308, one-character `&state` fix): accepted.** The fix is in the tree the parent read
  (§7.1); both builds exit 0 after it.
- **§5.2 (revert-restore for the old-tree measurements): accepted with a stated limit.** The restore
  is verified byte-identical (§7.1). The reversion itself is the builder's claim (diff vs the saved
  file = only the M141 additions; `grep -c LAGGED_EVENTS|M141` = 0 on the reverted tree) — the parent
  did not re-perform the revert, but the negctl evidence it produced is internally consistent: 0/10
  with full-timeout waits and the 50/50 diagnostic is not a shape a partially-fixed tree produces.
- **§5.3 (service restart during the negctl tally check): accepted.** The driver log survived with
  `ALLDONE`; the tally is from the 10 complete log files, which the parent re-read and re-counted
  (§7.2) — never from partial data.
- **§5.4 (no new follow-ups; tripwire stays): accepted.** The cap is 64 (§7.1); changing it on
  speculation would be the wrong move. If the tripwire ever fires, cap/burst is a parent decision
  then.

### 7.5 Parent's own correction: stale header comment in the gate script

The gate script's header comment (§4, lines 12–17 as the builder left it) said the worker script "is
served with a 100 ms delay … so the `realmCreated` event is born after the post-command drain on
every cycle". **The fixture has no such delay** — `/w.js` is served immediately; the deterministic
mechanism is the page timer (`setTimeout(..., 50)`), exactly as the inline comment at the cycle loop
correctly states and as §4.1(c) proves (the 100 ms fixture delay alone was a dead end: the fetch
happened inside the evaluate window). The parent fixed the header comment (comment-only, before the
parent's own runs; behavior identical) so the script no longer contradicts its own fixture. The
builder's runs used the unedited script — same behavior, same tallies. This is a documentation
blemish, not a gate defect: the gate's verdicts stand.

## §8. Logs

All under `~/workspace/m141-logs/`:

- `build-debug.log`, `build-release.log` (pre-reproduction builds, unmodified tree, exit 0, 3 warnings).
- `build-debug-fixed.log`, `build-release-fixed.log` (final-tree builds, exit 0, 3 warnings);
  `build-debug-fixed2.log`, `build-release-fixed2.log` (after the §5.2 restore — same source, exit 0,
  3 warnings); `build-debug-old.log` (reverted tree, exit 0, 3 warnings).
- `server-fixed.rs` (byte-identical copy of the fixed `server.rs`, used for the §5.2 restore).
- `silence-negctl-run{01..10}.log` — 10 old-tree runs of the new gate (0/10).
- `silence-negctl-plain-run{01..10}.log` — plain direct-create cycles, old tree (10/10 PASS, dead end).
- `silence-negctl-busy-run01.log` (PASS), `silence-negctl-busy-run02.log` (0 bytes, killed) — busy-tab
  load, old tree (dead end).
- `silence-fixed-run{01..10}.log` — 10 fixed-tree runs (10/10); `silence-restore-check.log` (one more
  fixed run after restore, PASS); `silence-smoke*.log` (early smoke runs, incl. the timer smoke that
  first reproduced).
- `raw-worker-realms-negctl-run{1..5}.log`, `raw-worker-realms-fixed-run{1..5}.log` (5/5 each).
- `battery-driver.log`, `battery-progress.txt`, `battery-default.log`, `battery-realtext.log`,
  `battery-nodefault.log`, `battery-stub.log`, `battery-true-nodefault.log`, `fuzz.log`,
  `battery-m11-style.log`, `battery-m11-geometry.log`; `tnd-failed-m141.txt` (diff-verified identical
  to M140).
- `regressions-driver.log`, `reg-*.log` (173); `wiki-proof.log` (Wikipedia proof, goto 10,725 ms).
- `raw-driver.log`, `raw-*.log`.
- `gate3-driver.log`.
- `probe-bidi.log`, `probe-cdp.log`, `probe-old.log`, `probe-old-proof.log` (Wikipedia proof, goto
  6,411 ms).
- `jscompat-bidi.log`, `jscompat-cdp.log`.

### §8.1 Honest record

- **Service restart during the negctl tally check** (§5.3): the driver log survived with `ALLDONE`
  and all 10 runs complete; the tally was read from the 10 complete log files afterwards, not from
  partial data.
- **Busy-load run 02 was killed** after ~4 min (evaluate and its drain stay serialized on the engine
  thread, so timer load delays both together). Abandoned as too slow + non-reproducing; the 0-byte log
  is kept as evidence.
- **The first fixed build failed** (§5.1, E0308, one-character fix). The fix was corrected and rebuilt;
  no suite was run on the uncompilable tree.
- **Raw old-tree runs used a revert-restore** (§5.2): the fix was reverted, the old tree rebuilt and
  measured, then the byte-identical fixed file restored and rebuilt, with a restore-check gate run.
  The plan's reproduction-before-fix order was kept for the gate itself (negctl before fix); only the
  raw §4.3 old-tree runs came after the fix, via this revert.
- **No suite was run beside another suite.** All runs sequential; no source edits while the battery ran.
