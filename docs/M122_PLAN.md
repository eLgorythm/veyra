# M122 Plan — Combined CDP+BiDi server (one process, one engine, two listeners)

## §0. Summary

**Problem:** `veyra devtools` (:9222) and `veyra bidi`
(:9223) are two separate processes, each starting its OWN
`EngineActor` (`EngineActor::start` at devtools
`server.rs:186`, bidi `server.rs:388`). Two engines, two
tab sets, invisible to each other. "Same core" is same
CODE, not same live instance. The M111 §2.3 cross-driver
gate — read one document from both protocols — has been
unimplementable since M111 because of this.

**Fix:** one process, one `EngineActor`, two listeners.
`veyra both` (new CLI subcommand) binds :9222 (CDP) and
:9223 (BiDi) on loopback, shares one engine thread, one
broadcast event channel, and one shutdown signal. A tab
created over BiDi appears in CDP `/json/list` and is
attachable via Playwright `connectOverCDP`; a tab created
over CDP appears in BiDi `browsingContext.getTree`; an
evaluate in one protocol is readable in the other.

Eval doc to write: `docs/COMBINED_SERVER_EVALUATION.md`
(§§0–6 yours; §7 is the parent's).

## §1. Parent audit (verified from the code, 2026-11-22)

- **The two starts are structurally identical.** Each
  `Server::start(port)` binds `127.0.0.1:{port}`
  (`port = 0` → ephemeral), creates its own
  `broadcast::channel::<TargetEvent>(64)`, its own
  `watch::channel(false)` shutdown, calls
  `EngineActor::start(ws_url, events_tx.clone())`, builds
  its `ServerState`, and spawns `serve(listener, state,
  engine_thread)`. Each `serve` drains connections, drops
  `state`, then joins the engine thread. Each server
  starts with ONE blank page (`about:blank`, tab 1).
- **`EngineActor` is `Clone`** (a handle: mpsc Sender +
  broadcast Sender + thread id + ws url — actor.rs:914).
  Sharing it is cheap; starting it twice is the bug.
- **`browser_ws_url` has exactly ONE consumer.**
  `EngineActor::start` stores it; the engine thread uses
  it only for `GetVersion`'s `ws_url` (actor.rs:2012 —
  the `/json/version` `webSocketDebuggerUrl`). So the
  combined actor MUST carry the CDP browser URL
  (`ws://127.0.0.1:{cdp_port}/devtools/browser/{browser_id}`),
  not the BiDi root URL (`ws://127.0.0.1:{bidi_port}/`) —
  the BiDi URL in `/json/version` would be wrong. The
  BiDi server never reads the actor's ws url for its own
  endpoint (`BidiServer::ws_url` is built from its port).
- **Events are already broadcast-shaped.** The actor
  exposes a subscribe (`actor.rs:1030`,
  `self.events.subscribe()`); both servers consume
  `TargetEvent`s from the channel. One channel with two
  subscribers is the normal broadcast pattern — no fan-out
  code is needed, only ONE channel instead of two.
- **`NEXT_SERVER_ID` is per-crate, not shared.**
  devtools `server.rs:75` and bidi `server.rs:92` each
  have their own `AtomicU64` starting at 1. Today two
  processes can both mint `browser-1`. The combined
  constructor must mint ONE `browser_id` (the CDP
  side's) and must not rely on the two counters being
  distinct.
- **Shutdown is per-server today, and that is the sharp
  edge.** Each server has its own watch channel; CDP
  `Browser.close` signals only its own
  (`server.rs:2307`), BiDi `browser.close` only its own
  (`dispatch.rs:136`). In combined mode one close must
  stop BOTH listeners AND the single engine thread —
  otherwise the process half-dies (one listener dead,
  engine alive, other listener serving a zombie). The
  combined constructor must share ONE shutdown Sender
  across both `ServerState`s (each `serve_async`
  already subscribes to its own state's channel, so a
  shared Sender stops both), and the engine
  `JoinHandle` must be joined EXACTLY once — each
  `serve()` currently takes ownership of it and joins
  it, so the combined path needs `serve` variants (or a
  combined `serve`) that do not take the engine handle.
- **What needs NO sharing.** BiDi `ServerState`:
  `SessionStore`, `network_targets`, `SandboxRegistry`,
  `WorkerRegistry`. CDP `ServerState`: `loader_ids`,
  `browser_id`. All per-server registries; neither
  protocol reads the other's. Tab ids are engine-minted
  in one id space — no collision. Worker events (M120)
  already flow through the actor's broadcast
  (`broadcast_worker_events`); both servers handle them
  per their own protocol from the same channel.
- **The single choke point already exists.** M114's
  comment in `engine_thread_main` (actor.rs:2012 area):
  "every command from both servers funnels through this
  loop" — combined mode makes it literally one loop.
  The M114 clock refresh at the top of the `Ok(cmd)` arm
  covers both protocols with no change.
- **Where the combined code lives.** The two server
  crates do NOT depend on each other; the CLI crate
  (`veyra-cli`) depends on both. The combined handle
  therefore lives in `veyra-cli` (or in a new thin crate
  — builder decides and records why), built from
  `start_with_actor`-style constructors on each server
  (the existing `start(port)` keeps starting its own
  engine — do NOT change its contract; the combined path
  is an additional constructor, not a rewrite of the
  single-protocol path).

## §2. What to build

### §2.1 The combined constructor

- `EngineActor::start` called ONCE, with the CDP
  `browser_ws_url` and ONE `broadcast::channel(64)`.
  One `watch::channel(false)` shutdown, shared.
- Both `ServerState`s built from the same cloned actor,
  the same events Sender, the same shutdown Sender.
  One `browser_id`, minted once (CDP side).
- Both listeners bound loopback-only (`127.0.0.1`,
  with the existing `debug_assert!(local.ip().is_loopback())`
  in both paths — the combined constructor must keep
  both asserts, and the loopback-only property must be
  asserted in a test on BOTH listeners).
- Both `serve` loops spawned; the engine `JoinHandle`
  joined exactly once, by the combined handle (not by
  either `serve`). Decide the shape (serve variants
  that take `Option<JoinHandle>` vs a combined `serve`
  that owns the handle) and record it.
- `veyra both [--cdp-port 9222] [--bidi-port 9223]`
  (defaults 9222/9223). Prints both endpoints the way
  the two subcommands do today (CDP: listening line +
  `webSocketDebuggerUrl` + `version` + `list` URLs;
  BiDi: listening line + `webSocketDebuggerUrl`).
  `Ctrl-C` or EITHER protocol's close stops the whole
  process (both listeners + engine). The existing
  `veyra devtools` and `veyra bidi` subcommands keep
  working unchanged — the combined path is additive.

### §2.2 The cross-driver gate (the M111 §2.3 gate, finally)

One script, both drivers, one server process:
1. Start `veyra both` (ephemeral ports or the defaults
   — the script must read the printed URLs, not assume
   ports).
2. **BiDi → CDP visibility.** Puppeteer BiDi creates a
   tab, navigates to a fixture, sets
   `document.title`. Playwright `connectOverCDP` to the
   CDP port lists it in `/json/list` (same tab id, same
   title) and attaches; `page.evaluate` reads the title
   the BiDi side set.
3. **CDP → BiDi visibility.** Playwright CDP creates a
   tab, sets a title; a raw-WS BiDi client sees it in
   `browsingContext.getTree` (same context id) and
   `script.evaluate` reads the title.
4. **Events cross the boundary.** A navigation started
   over BiDi emits `Page.loadEventFired` (or
   `Page.frameNavigated`) to a CDP session attached to
   the same tab, and a navigation started over CDP emits
   `browsingContext.navigationCommitted` to a BiDi
   session subscribed to the same context. (One event
   each way is enough — this is a visibility gate, not a
   second network suite.)
5. **Single blank tab at startup.** At server start,
   `/json/list` shows exactly ONE page target and
   `browsingContext.getTree` shows exactly ONE context
   (today two processes = two tab-1s; combined must
   have one).
6. **Close from either side stops the process.** Send
   `browser.close` over BiDi (and, in a second run,
   `Browser.close` over CDP); the process exits (exit
   code / port-closed within a bounded wait — the gate
   asserts the ports stop answering, not a specific
   exit code, since Ctrl-C vs protocol close differ).
7. **Loopback-only on both listeners.** Assert both
   `local_addr().ip().is_loopback()` (unit test on the
   combined handle, same shape as the existing
   per-server tests).

### §2.3 What NOT to change

- No engine change. No protocol change. No change to
  either server's single-protocol `start` contract.
- No change to session handling: CDP sessions and BiDi
  sessions stay independent (a CDP page session and a
  BiDi session on the same tab are two different
  connections; neither may see the other's session
  state — the gate asserts visibility of TABS, not of
  sessions).
- No change to the M114 clock refresh, the M50
  interception refcounts (they are per-target, and the
  target id space is shared — verify by read that the
  interception map is keyed by tab id, not by server),
  or the M120 worker registries (BiDi-side only; CDP
  worker targets come from the same engine worker ids).
- The `NEXT_SERVER_ID` per-crate counters stay as they
  are for the single-protocol paths; the combined path
  mints its own single id (do NOT "fix" the counters
  into a shared static — out of scope).

## §3. Gates (§4 of the eval)

- **Cross-driver gate** (§2.2, 1–6): one script driving
  Puppeteer BiDi + Playwright CDP against one `veyra
  both` process. Kept as a permanent regression. (It is
  a live-process gate, not a unit test — it spawns the
  binary, like the existing gate scripts do.)
- **Loopback test** (§2.2.7): unit test on the combined
  handle (both listeners loopback), plus a negative
  check that the combined constructor refuses a
  non-loopback bind the same way the single servers do
  (or record why that check is not applicable — the
  bind address is hardcoded `127.0.0.1` in both paths).
- **Close-behavior gate** (§2.2.6): both directions
  (BiDi close, CDP close), each in its own server run.
- No new engine tests (no engine change). No battery
  delta is expected beyond the new gate's registration
  (regressions +1); if any battery phase moves, the
  change leaked into the engine and must be reverted
  (M11 lesson).

## §4. Verification tallies (expected)

- Builds debug + release: exit 0; warnings = the same 3
  pre-existing (`bindings.rs:893/914`,
  `observer.rs:215`).
- Battery: default **1563**, realtext **1583**,
  nodefault **1563**, stub **52**, TND **73/47**, fuzz
  **2000/2000**, M11 ✓✓, cross-check **4834/47** —
  EXACTLY the M121 numbers (zero delta: no engine
  change).
- Regressions **137 → 138** (the one new cross-driver
  gate), raw **14/14**, Gate 3 **23/23**, probes **11/11**
  both drivers, old probe **3/3** as-run.
- Suite: regressions 137 → 138.

## §5. Follow-ups (named, not authorized)

- The THREE Testing efforts (capability-aware re-run,
  Puppeteer BiDi vs Playwright CDP audit, JavaScript
  Standard Compatibility Tests) — El's trigger: run
  AFTER the chain finishes entirely, i.e. after THIS
  milestone. The parent sends the order to the Testing
  Veyra chat then, not before.
- Shared listener registry (M121 §6).
- Per-name gates for the other 23 window-reflecting
  names (M119 §6).
- `frameset.onload` (M119 §6).

## §7. [PARENT — to be written by the parent agent]

## §8. Logs

- Builder logs: `~/workspace/m122-logs/` — NEVER in
  `m122-logs-v/`.
- Parent logs: `~/workspace/m122-logs-v/`.
- Copy ALL suite drivers from `~/workspace/m121-logs-v/`
  and update the hardcoded `L=` in EVERY one to
  `~/workspace/m122-logs` (builder) / `~/workspace/m122-logs-v`
  (parent) FIRST — NOTE: the M121 parent drivers' `L=`
  line is `L=$HOME/workspace/m121-logs-v` (already ends
  in `-v`); the sed pattern must match the FULL old
  value `m121-logs-v`, not the `m121-logs` prefix (the
  M119 parent lesson). Then diff all of them against the
  previous milestone's before the first run. The
  regressions driver globs `puppeteer-*.mjs` — if the
  cross-driver gate is named `puppeteer-*.mjs` it comes
  in via the glob; if it is named otherwise, register it
  explicitly like the raw gates (M98 precedent) and say
  so in the eval.
- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates. Run suites
  SEQUENTIALLY; never start a second full cargo run beside a
  live one. All workspace battery runs use `--no-fail-fast`.
