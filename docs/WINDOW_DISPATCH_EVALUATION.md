# M113 EVALUATION — Deferred cross-realm window dispatch (`window.dispatchEvent`)

## §0. What this milestone is

M112 closed the node-dispatch half of the M111 deferred drain
(`dispatchEvent()` + `.click()` and every other
`dispatch_js_event` caller). The window half was still open
(M112 §6, M111 §6): `window.dispatchEvent(...)` from a sandbox
realm ran the SANDBOX's window listeners synchronously and the
MAIN realm's window listeners never ran — not synchronously, not
deferred. M113 extends the drain to window dispatches, mirroring
M112 exactly: queue the dispatch, replay the full window walk in
main at the next command.

## §1. What shipped

### §1.1 A window variant of the pending entry — `crates/veyra-js/src/runtime.rs`

- `DispatchTarget` (new, line ~1133): `Node(NodeRef) | Window` —
  a type-safe target enum, preferred over a bool flag + an
  `Option<NodeRef>` (plan §2.1). `PendingInlineDispatch.target`
  is now a `DispatchTarget` (was a bare `NodeRef`).
- `DispatchTarget` is re-exported from `veyra-js` (`lib.rs`) and
  from `veyra-engine-api` (`lib.rs`) so the engine drain can
  match on it.
- `BoaRuntime::dispatch_event_at_window_for_drain` (new, next to
  `dispatch_event_for_drain`): constructs a fresh `EventState` +
  `wrap_event` in the MAIN runtime and calls
  `dispatch_event_at_window` — the full window walk, so the main
  realm's `addEventListener` AND `on*` window handlers (both
  live as entries in `window_listeners` since M101) fire against
  the main global. NO body-onload bridge — that belongs to
  `dispatch_load` only; a replayed `window.dispatchEvent` must
  not run it.

### §1.2 One queueing helper, three callers — `crates/veyra-js/src/events.rs`

- `queue_inline_dispatch` now takes a `DispatchTarget` (was
  `&NodeRef`). Same guard (`!is_document_realm`), same
  one-entry-per-dispatch rule. Called by all three disjoint
  dispatch paths: `dispatch_js_event` (fresh events,
  `DispatchTarget::Node`), `dispatch_event_at_node`
  (already-constructed events, `DispatchTarget::Node`), and
  `dispatch_event_at_window` (window events,
  `DispatchTarget::Window`, queued before the walk — new in
  M113). The replay runs on the main runtime, so it can never
  re-queue itself — same guarantee as M112, by construction.
- `drain_pending_inline_dispatches` (`lib.rs:1770`) branches on
  the target: Node entries → `main.dispatch_event_for_drain`
  (unchanged); Window entries →
  `main.dispatch_event_at_window_for_drain` (new).

### §1.3 Gate — `crates/veyra-bidi/tests/client/puppeteer-window-dispatch-bidi.mjs`

New Gate 1 BiDi script (raw-WS BiDi client for the sandbox,
Puppeteer for the main realm; local HTTP fixture, title
"Window Fixture"). 6 assertions: (sync) main listener silent
inside the sandbox evaluate; (sandbox-self) the sandbox's own
listener fires synchronously; (deferred) main listener fires
deferred, exactly once; (deferred-on) main `window.onmessage`
fires deferred; (control) main dispatch fires synchronously;
(iso) sandbox sees no main globals. The control uses counters,
not booleans, so its value is not absorbed by the deferred
check (the M112 (8b) nit, avoided by design).

### §1.4 Engine tests — `crates/veyra-engine-api/tests/sandbox_realms.rs` (15 tests)

4 new tests (§4.3): window dispatch runs the main listener
deferred; exactly-once over two dispatches; the sandbox's own
listener fires synchronously; main `window.onmessage` fires
deferred. The 11 M111/M112 tests are untouched.

## §2. Deviations from the plan (all with reasons)

### §2.1 Event type is 'message', not 'ping' — the plan's literal `onping` does not exist

The plan §4.1/§4.3 says the gate and tests use a `window.onping`
IDL handler. `onping` is NOT one of the 94 M101 names in
`EVENT_HANDLER_NAMES` (`bindings.rs:7342` — the WHATWG
`GlobalEventHandlers` + `WindowEventHandlers` list; `'ping'` is
not a standard event type). Setting `window.onping = fn` would
only create an ordinary expando property — the M101 setter is
installed per table name, so there is no accessor to register a
listener. The gate and all four engine tests therefore use event
type `'message'` and `window.onmessage` (in the table; no other
engine dispatcher of `'message'` exists in the gate fixture —
the only other `'message'` dispatcher is the WebSocket inbound
path, `ws_bindings.rs:369`, and the fixture opens no socket).
The semantics are identical to the plan's intent: an arbitrary
window event type with a real IDL handler. Assertion numbering
and names are unchanged.

### §2.2 No other deviations

No changes to drain sites, replay, contract, or window phases
of node dispatches (still out of scope per plan §1.1 — the
M111/M112 replay already runs the MAIN window phases). The
three pre-existing `cargo check` warnings in `veyra-js`
(`bindings.rs:884, 905`, `observer.rs:215`, unused `mut` —
M111 code) are untouched.

### §2.3 Engine-driven window dispatches run on the main runtime only (plan §2.3 finding)

Verified, not assumed: every engine-driven caller of
`dispatch_event_at_window` / `dispatch_event_at_node` for the
window phases runs on `tab.runtime` (the MAIN runtime):
`dispatch_hashchange` (`lib.rs:2055`, `tab_js.runtime`),
`dispatch_dom_content_loaded` / `dispatch_load`
(`lib.rs:3747/3759`, `tab.runtime`), `dispatch_popstate` /
`dispatch_hashchange` (`lib.rs:4942/4964`, `tab.runtime`). No
call site runs on a sandbox runtime, so the
`!is_document_realm` guard in `queue_inline_dispatch` is a
no-op for all of them — none can queue a spurious drain entry.
No code change needed; recorded here.

## §3. Gates

### §3.1 BiDi — `puppeteer-window-dispatch-bidi.mjs` (NEW)

**6/6, exit 0** (first run). (sync) ✓ main listener silent
inside the sandbox evaluate; (sandbox-self) ✓ sandbox listener
fires synchronously; (deferred) ✓ main listener fires deferred,
exactly once; (deferred-on) ✓ main `onmessage` fires deferred;
(control) ✓ main dispatch fires synchronously; (iso) ✓ sandbox
sees no main globals. Log: `~/workspace/m113-logs/gate1-bidi.log`.

## §4. Engine unit tests — `crates/veyra-engine-api/tests/sandbox_realms.rs` (15 tests)

**15/15 passed** — the file grew from 11 tests to 15. Neighbours:
`inline_scope_chain` 9/9, `inline_handlers` 7/7, `readystate` 4/4,
`exceptions` 5/5, `bidi_locate_nodes` 14/14, `domcontentloaded_load`
10/10 (run because DCL/load use `dispatch_event_at_window`).
BiDi lib 81/81.

1–11. The M111/M112 tests, untouched, all green (tests 6/9/10
    pin the helper refactor didn't break the node paths).
12. `sandbox_window_dispatch_runs_main_listener_deferred` —
    sandbox `window.dispatchEvent` runs the main window listener
    deferred (§1.1).
13. `sandbox_window_dispatch_exactly_once_over_two_dispatches`
    — two dispatches, exactly two listener runs, no re-queue.
14. `sandbox_window_dispatch_runs_sandbox_listener_synchronously`
    — the sandbox's own listener fires in the sandbox walk.
15. `sandbox_window_dispatch_runs_main_onmessage_deferred` —
    main `window.onmessage` fires deferred in the drain replay.

## §5. Battery / regressions / raw / gate3 / probes

**Battery** (`run-battery.sh --no-fail-fast`, 2026-11-21 20:56–21:28 WIB):

| phase | passed | failed | M112 baseline |
|---|---|---|---|
| default | 1533 | 0 | 1529/0 (+4: the new `sandbox_realms` tests) |
| realtext | 1553 | 0 | 1549/0 (+4) |
| nodefault | 1533 | 0 | 1529/0 (+4) |
| stub | 52 | 0 | 52/0 (unchanged) |
| true-nodefault (TND) | 73 | 47 | 73/47 (unchanged; failing binaries identical to M112: `bidi_locate_nodes` 3/10, `hit_test` 2/2, `keyboard` 0/14, `multitab` 0/12, `touch` 0/9; raw-grep and paired counts agree) |
| fuzz | 2000/2000, 0 panics | slowest 10,619 µs (cold iteration #0) | 2000/2000 |
| M11 style | ✓ | — | ✓ |
| M11 geometry | ✓ | — | ✓ |

Cross-check: **4744/47** (= 1533 + 1553 + 1533 + 52 + 73 passed
/ TND failures; M112 was 4732/47 — the +12 is exactly 4 + 4 + 4,
the new-test count, nothing else). Suite **142 → 146** (4 new
`sandbox_realms` tests).

**Regressions** (`run-regressions.sh`): **129/129, 0 failures** —
the new gate `puppeteer-window-dispatch-bidi.mjs` joins the
`puppeteer-*.mjs` glob automatically and passes 6/6 inside the
run; the M111 BiDi gate 7/7 + CDP gate 5/5, the M112 testcap
deferred-handlers gate 6/6, the M107 second-nav and M105 await
gates stay green; `playwright-window-events` /
`puppeteer-test-window-events` (§4.2) stay green.

**Raw** (`run-raw.sh`): **11/11**.

**Gate 3** (`run-gate3.sh`): **23/23**.

**Probes**: modern 11/11 on BOTH drivers (inside regressions,
`firstFailure: null` on all 22 site runs). Old probe (Wikipedia,
Playwright): PASS as-run (goto 8,605 ms, bodyChars 146,731,
exit 0).

**Code changed**: three `.rs` files — `crates/veyra-js/src/
runtime.rs` (`DispatchTarget` enum, `PendingInlineDispatch.target`
type, `dispatch_event_at_window_for_drain`), `crates/veyra-js/
src/events.rs` (`queue_inline_dispatch` generalized to
`DispatchTarget`, three call sites), `crates/veyra-engine-api/
src/lib.rs` (drain branches on the target; `DispatchTarget`
re-export) — plus `crates/veyra-js/src/lib.rs` (re-export),
`crates/veyra-engine-api/tests/sandbox_realms.rs` (4 new tests),
and the new gate script. The three pre-existing `cargo check`
warnings in `veyra-js` (`bindings.rs:884, 905`,
`observer.rs:215`) are untouched.

## §6. Follow-ups (named, not authorized — the rest of the chain)

- IDL-set node `on*` with no content attribute (no drain trigger).
- `stopPropagation` / `preventDefault` feedback (needs sync delivery).
- Synchronous cross-realm delivery (`Rc<RefCell<BoaRuntime>>`
  TabJs refactor).
- Timer-clock staleness (M111 §2.7).
- `run_scripts` main-vs-sandboxed order (unpinned, M111 §2.5).
- First-use-tax alternative (M107 §7.5).
- Session-scoped preload-script storage (M108 §5).
- Module namespace identity across realms (unprobed).
- `window.onload` / `body.onload` unification (M110 §6).
- Dedicated-worker realms (`unsupported operation`).
- Combined CDP+BiDi server (M111 §2.3).

## §7. Parent verification (parent only)

### §7.1 Builds

Debug + release `cargo build --offline`, both exit 0. The only
warnings are the three pre-existing `unused mut` in `veyra-js`
(`bindings.rs:884, 905`, `observer.rs:215`) — untouched by M113,
confirmed by a fresh `cargo build -p veyra-js` listing exactly
those three locations.

### §7.2 Code audit (read, not trusted)

- `queue_inline_dispatch` (events.rs:47): the `!is_document_realm`
  guard and the shared-queue push are exactly the M112 helper,
  now taking a `DispatchTarget`.
- Three call sites, disjoint: `dispatch_js_event` (events.rs:93,
  `Node`), `dispatch_event_at_node` (156, `Node`),
  `dispatch_event_at_window` (250, `Window` — queued BEFORE
  `run_window_phase`). No path can queue twice.
- Drain branch (lib.rs:1780): `Node` → `dispatch_event_for_drain`
  (unchanged); `Window` →
  `dispatch_event_at_window_for_drain` (runtime.rs:3144), which
  builds a fresh `EventState` + `wrap_event` in the main runtime
  and calls `dispatch_event_at_window`. Read in full: NO
  body-onload bridge, as the plan requires.
- Re-exports: `DispatchTarget` from `veyra-js` (lib.rs:205) and
  `veyra-engine-api` (lib.rs:62).
- §2.1 deviation VERIFIED, and the parent's own grep caught a
  subtlety worth recording: `EVENT_HANDLER_NAMES` stores BARE
  event-type names (`"message"`, not `"onmessage"`), so the
  parent's first grep for `"onmessage"` returned nothing. Reading
  the table (bindings.rs:7327) settles it: `"message"` IS in the
  WindowEventHandlers row, `"ping"` is nowhere in the table — the
  plan's `onping` would indeed have been an expando, and the
  `'message'`/`onmessage` substitution is correct. The gate
  fixture opens no page-side socket — the `ws` in the gate
  script is the harness's own BiDi connection (line 110), not a
  page `WebSocket` — so no other `'message'` dispatcher exists
  in the fixture. The control uses counters, not booleans: the
  M112 (8b) nit is avoided by design, as the eval claims.
- §2.3 VERIFIED: the engine-driven window dispatchers
  (`dispatch_js_dom_content_loaded` / `dispatch_load` /
  `dispatch_readystatechange`, lib.rs:3747/3759;
  `dispatch_popstate`, 4942/4964; `dispatch_hashchange`, 2055)
  all run on `tab.runtime` (main). The guard is a no-op for
  them, as claimed.

### §7.3 Gate 1 — BiDi (own re-run)

`puppeteer-window-dispatch-bidi.mjs`: **6/6, exit 0** (own log
`~/workspace/m113-logs-v/gate1-bidi.log`). All six assertions
pass as named: (sync), (sandbox-self), (deferred) exactly once,
(deferred-on), (control), (iso).

### §7.4 Engine unit tests (own runs)

`sandbox_realms` **15/15**; neighbours `bidi_locate_nodes`
14/14, `domcontentloaded_load` 10/10, `exceptions` 5/5,
`inline_scope_chain` 9/9, `inline_handlers` 7/7, `readystate`
4/4; BiDi lib **81/81**. All match the builder exactly.

### §7.5 Battery (own run, `~/workspace/m113-logs-v/`)

| phase | passed | failed | M112 baseline |
|---|---|---|---|
| default | 1533 | 0 | 1529/0 (+4) |
| realtext | 1551 | 2 (flakes, see below) | 1549/0 (+4, total 1553) |
| nodefault | 1533 | 0 | 1529/0 (+4) |
| stub | 52 | 0 | 52/0 |
| true-nodefault (TND) | 73 | 47 | 73/47 (unchanged) |
| fuzz | 2000/2000, 0 panics | slowest 10,696 µs (cold #0) | 2000/2000 |
| M11 style | ✓ | — | ✓ |
| M11 geometry | ✓ | — | ✓ |

- Realtext exit 101 (builder: exit 0) — the two failures are
  the STANDING microbenchmark flakes
  (`text::real::resolve_microbench::microbenchmark_split_sane`,
  `probe_stats::tests::m18_microbenchmark_split_sane`), both
  in `veyra-layout`, both load-sensitive timing assertions with
  nothing to do with dispatch. Isolated re-run on the idle VM:
  **4/4 pass**. Confirmed flakes, not a regression. Realtext
  total is 1551 + 2 = 1553, exactly the builder's total.
- TND failing binaries identical to M112 (verified by
  `Running` → `FAILED` mapping): `bidi_locate_nodes` 3/10,
  `hit_test` 2/2, `keyboard` 0/14, `multitab` 0/12, `touch`
  0/9. Raw-grep and paired counts agree at 73/47.
- Cross-check: **4742/47 as-run** (1533 + 1551 + 1533 + 52 +
  73); **4744/47 with the two flakes re-run green** — the
  builder's number. Suite **142 → 146** (4 new tests).

### §7.6 Regressions / raw / Gate 3 / probes (own runs)

- **Regressions: 129/129, 0 failures** — the new gate joins
  the `puppeteer-*` glob and passes 6/6 inside the run.
- **Raw: 11/11. Gate 3: 23/23.**
- Modern probes: **11/11 on BOTH drivers** (11
  `firstFailure: null` per driver log, counted from the
  regressions per-script logs).
- Old probe (Wikipedia, Playwright): the regressions run hit
  the STANDING Wikipedia flake — screenshot step timed out
  at 10 s on the DEBUG binary (goto 8,514 ms, title read
  5,884 ms, bodyChars 146,729; the page itself loaded fine).
  Proof run per the standing rule (copy in the client dir,
  `10_000` → `30_000` + release binary, diff-verified —
  exactly the timeout + binary lines — run, delete):
  **exit 0, `firstFailure: null`, goto 3,682 ms, bodyChars
  146,731** (log `~/workspace/m113-logs-v/old-probe-proof.log`).
  Confirmed flake, not a regression; proof copy deleted.

### §7.7 Verdict

**M113 DONE.** The window half of the deferred drain is closed
with the same shape as M112: one queueing helper, three disjoint
call sites, a drain replay that runs the full main window walk
(listeners AND `on*`, exactly once per dispatch), and a gate
that proves sync-silence, deferred fire, sandbox-self fire,
and the main control. No deviation beyond the plan-approved
`'message'`-for-`'ping'` substitution (§2.1, verified above).
No behaviour change for main-realm dispatch or for the
engine-driven window events (DCL/load/hashchange/popstate).
Next in the chain: M114 timer-clock staleness (audit notes
already prepared in `~/workspace/m113-logs-v/m114-audit-notes.md`).
