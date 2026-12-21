# M121 Plan — Synchronous cross-realm delivery

## §0. Summary

**Problem:** everything cross-realm in Veyra is deferred. A
sandbox dispatch runs the sandbox's OWN listeners
synchronously, queues ONE `PendingInlineDispatch`, and the
main realm's listeners + inline handlers only run later,
in the drain replay at the end of the BiDi/CDP command
(`after_js_for_in_realm` → `drain_pending_inline_dispatches`).
Three named remainders follow from that shape (M111 §2.9,
M112 §6, M113 §6):
1. **IDL-set node `on*` with no content attribute** — "no
   drain trigger" (M111 §2.9, carried into M113 §6).
2. **`stopPropagation` / `preventDefault` feedback** — a
   main handler's `stopPropagation` cannot stop the
   already-finished sandbox walk, and its `preventDefault`
   cannot flip the walk's return value or suppress the
   click default action (the code says so itself,
   `events.rs` above `dispatch_event_at_node`).
3. **Synchronous same-evaluation delivery** — a handler
   dispatched from a sandbox does not run within the same
   evaluation; it runs at the end of the command.

**Fix:** (a) probe all three first — (1) may already be
closed by the M112/M113 full-walk drain replay, in which
case record it CLOSED-BY-PROBE (M118 precedent) and build
nothing for it; (b) the `Rc<RefCell<BoaRuntime>>` TabJs
refactor, so a sandbox walk can call into the main
runtime mid-walk; (c) a synchronous merged walk: at each
node/phase the main realm's listeners for that
(node, type, phase) run in the same walk, with a shared
feedback channel carrying `propagation_stopped` /
`default_prevented` back into the sandbox walk's return
value and the click default-action decision. If sync
delivery covers all three dispatch paths, the deferred
drain (`queue_inline_dispatch` + `drain_pending_inline_dispatches`)
becomes dead code — delete it ONLY if the gates prove
every path is covered; never leave a dead queue behind
unexamined.

Eval doc to write: `docs/SYNC_DELIVERY_EVALUATION.md`
(§§0–6 yours; §7 is the parent's).

## §1. Parent audit (verified from the code, 2026-11-22)

- **The drain, as it stands.** `queue_inline_dispatch`
  (`events.rs:104`) is called by ALL THREE disjoint
  dispatch paths (`dispatch_js_event` fresh events,
  `dispatch_event_at_node` constructed events,
  `dispatch_event_at_window` window events) — one entry
  per dispatch, never per node, no-op in the document
  realm. The engine drains in `after_js_for_in_realm`
  (`lib.rs:1970`, at :1975 — FIRST, before the mutation
  snapshot) and at three engine-driven dispatch sites
  (:2821, :2927, :3647). `drain_pending_inline_dispatches`
  (:1918) replays each entry in main via
  `dispatch_event_for_drain` (`runtime.rs:3397`, the FULL
  walk via `dispatch_js_event` — deliberately NOT
  `dispatch_event`, so the click default action does not
  run twice) or `dispatch_event_at_window_for_drain`
  (:3421, full window walk). The drain's boolean return
  is IGNORED (statement call, :1929-1935).
- **The walk.** `run_propagation_walk` (`events.rs:240`):
  window capture → node capture → target → bubble →
  window bubble. `run_phase` (:898) syncs the content
  attribute (`sync_inline_handler_for_dispatch` — no-op
  in a sandbox, compiles in main), snapshots
  `listeners`, and in a sandbox walk SKIPS the inline
  entry compiled by the compile-on-read getter (the
  drain owns inline handlers); IDL-set entries are NOT
  skipped ("a handler set from this realm runs here").
  `finish` (:357) returns `!(cancelable &&
  default_prevented)`. Rust listeners mirror their flags
  back into the shared `EventState` at the end of
  `run_phase`.
- **Where IDL-set `on*` lives.** The M101 setter installs
  a `ListenerEntry` into `listeners`, tracked by
  `node_on_handlers` (`runtime.rs:1339`; setter
  `bindings.rs:7726`; removal `remove_live_on_handler`
  :7477 removes BOTH the IDL ref and the inline ref).
  `run_phase` snapshots `listeners` — so an IDL-set entry
  in MAIN is, on the face of it, replayed by the drain's
  full walk. That is why (1) is a PROBE question, not a
  foregone fix: the M111 §2.9 sentence predates the M112
  full-walk replay, and M112 already corrected one
  §6 sentence of the same paragraph as wrong ("the
  unqualified wording was wrong"). Do NOT build a fix
  for (1) until the probe says it is broken.
- **The refactor scale — the M111 "~30-site" estimate is
  STALE.** `grep` over `crates/veyra-engine-api/src/lib.rs`
  finds **69 sites** touching `tab.runtime` /
  `tab.sandbox_runtimes` / `tab.worker_runtimes` (or
  `runtime.as_mut/as_ref`), and **39 sites** mentioning
  `sandbox_runtimes` / `worker_runtimes` across `lib.rs` +
  `devtools actor.rs`. M120 added `worker_runtimes` after
  the estimate. Re-count from the code when scoping the
  refactor; do not quote "~30".
- **TabJs shape today** (`lib.rs:160`): `runtime:
  Option<BoaRuntime>`, `sandbox_runtimes: HashMap<String,
  BoaRuntime>`, `worker_runtimes: HashMap<u64,
  WorkerRuntime>` — all owned values, no shared
  ownership. The engine picks the running runtime via
  `running_runtime(tab, sandbox)`. Workers have no DOM
  and cannot dispatch DOM events — the merged walk is a
  main↔sandbox concern only; workers are out of scope
  except that the refactor must not break them (their
  runtimes ride the same `TabJs`).
- **What sync delivery must NOT break.** The drain's
  double-fire guards: the click default action runs
  exactly once (sandbox walk's `dispatchEvent` binding);
  the drain replay deliberately avoids `dispatch_event`
  for that reason. A merged walk must preserve it: the
  default action decision belongs to ONE walk, and the
  feedback channel must carry `preventDefault` INTO that
  decision, not run the action a second time. The M112
  (8a) measurement lesson also stands: sync-silence (or
  sync-firing) must be measured via a shared-DOM
  observable INSIDE the sandbox evaluate itself, never
  by a main-realm read after the evaluate returns.

## §2. Probe first (mandatory — before the fix)

1. **IDL-set `on*`, no content attribute.** Main realm:
   `el.onclick = () => { document.title = "idl-fired"; }`
   (NO `onclick` attribute on the element). Sandbox
   evaluate: `el.click()` (or `dispatchEvent`), then read
   `document.title` INSIDE the same sandbox evaluate
   (sync — expect NOT fired yet) and again from main
   after the command (deferred — the question). If it
   fires deferred, remainder (1) is CLOSED-BY-PROBE:
   the M112 full-walk replay already covers it; record
   the probe and move on. If it does NOT fire, find the
   mechanism (which map the entry lives in, which
   snapshot skips it) before designing a fix.
2. **Feedback, `stopPropagation`.** Sandbox dispatches
   `click` on a child. Main has a bubble listener on an
   ancestor that calls `stopPropagation()`; the sandbox
   has a bubble listener on a HIGHER ancestor that sets a
   shared-DOM flag. Today the higher sandbox listener
   still runs (the drain cannot stop a finished walk) —
   prove it, then the fix must make it NOT run.
3. **Feedback, `preventDefault` + return value.**
   Sandbox `el.dispatchEvent(new Event("click",
   {cancelable: true}))` where main's handler calls
   `preventDefault()`; assert the sandbox
   `dispatchEvent` return value AND the click default
   action. Today the return is `true` (not prevented)
   — prove it, then the fix must make it `false` and
   suppress the default action exactly once.
4. **Synchrony.** Sandbox evaluate dispatches, then
   reads a shared-DOM observable set by a main handler
   INSIDE the same evaluate. Today: unset until the next
   command. After the fix: set.
5. **Window path.** The same three probes for a window
   dispatch (`window.dispatchEvent(new Event("message"))`
   from a sandbox; main `window.onmessage` IDL-set +
   `addEventListener`).

## §3. What to build

### §3.1 Step 1 — the refactor, behavior-identical

- `TabJs` runtimes become `Rc<RefCell<BoaRuntime>>`
  (main, per-sandbox, per-worker — one shape for all
  three, or record why a kind differs). Every use site
  is re-typed; NOTHING else changes in this step.
  Gate for the step: the full battery + regressions
  tallies are byte-identical to the M120 baselines
  (§5). If a tally moves, the refactor is wrong, not
  the tally — revert and re-scope (M11 lesson).
- While re-typing, keep `running_runtime(tab, sandbox)`
  as the single selection point; do not scatter
  `borrow_mut()` call sites that can panic on re-entry
  (the M101 setter trap: a `borrow_mut()` in an `if let`
  scrutinee lives for the whole body — the same trap
  `sync_inline_handler`'s comment warns about).

### §3.2 Step 2 — the merged walk + feedback channel

- **Hook point.** When the sandbox walk reaches a
  node/phase, it must ALSO run main's listeners for
  that (node, type, phase) — in the same walk, before
  the walk moves on. The hook runs main's entries
  against a main-realm event wrapper (a DIFFERENT JS
  object from the sandbox's event — two realms, two
  globals; record this honestly: `event.target` etc.
  are the same NODE, the wrapper object identity
  differs across realms, exactly as `dispatchEvent`
  return values already differ by realm today).
- **Order decision (builder settles, records, gates).**
  Candidates: (a) sandbox listeners first, then main,
  per node/phase; (b) main first, then sandbox; (c)
  global registration order via a shared sequence
  number (needs the shared listener registry M111 §2.9
  says does not exist — the expensive option). The
  spec's model is ONE registry in registration order;
  Veyra cannot observe a global order without one, so
  the choice is a Veyra-defined order — pick one,
  justify it from the closest spec reading, and make
  the gate assert THAT order, not "some order".
- **Feedback channel.** Main's walk writes
  `propagation_stopped` / `default_prevented` into a
  shared cell the sandbox walk reads after EACH phase
  (not just at the end — a main ancestor's
  `stopPropagation` must stop the sandbox bubble
  mid-walk). The channel lives in `SharedDocState`
  (per-dispatch slot, cleared at walk start — never a
  stale flag from an earlier dispatch) or in the
  `PendingInlineDispatch` entry — pick one and record
  why. The sandbox walk's `finish` returns
  `!(cancelable && default_prevented)` with the
  merged flags, and the click default action consults
  the merged flag exactly once.
- **Inline handlers in the merged walk.** The sandbox
  walk today SKIPS the getter-compiled inline entry
  (the drain owns it). In the merged walk the main
  runtime's `sync_inline_handler_for_dispatch` must run
  at the same node/phase — the main walk's own
  `run_phase` already does this when called on main;
  decide whether the hook reuses main's `run_phase`
  wholesale per node (simplest: one function, two
  callers) or duplicates its snapshot logic (forbidden
  unless justified — a second copy of the loop is how
  M28's refactor happened in the first place).
- **Window path.** Same hook for
  `dispatch_event_at_window`: main's `window_listeners`
  run in the same window walk. The M119 body-attribute
  sync runs in main as today (it already does — the
  sync is document-realm-only and the merged walk calls
  main's `run_phase`, which calls it).
- **What happens to the drain.** If the merged walk
  covers all three dispatch paths (fresh, constructed,
  window), `queue_inline_dispatch` +
  `drain_pending_inline_dispatches` have no caller left
  that needs them: DELETE both, plus
  `PendingInlineDispatch`, plus the drain replay
  functions — but only after the gates prove each path
  (a drain entry left behind by an un-covered path is a
  silent double-fire or a silent drop; grep for every
  `queue_inline_dispatch` call site and account for
  each one in the eval). If ANY path cannot go sync
  (name it), the drain stays for exactly that path and
  the eval says why.

### §3.3 Scope boundary

- Main↔sandbox DOM-event delivery only. No shared
  listener registry (that is a bigger milestone — the
  order decision in §3.2 is Veyra-defined, not a
  registry). No worker dispatch (workers have no DOM).
  No MutationObserver change (already cross-realm via
  the shared log). No `run_scripts` order change
  (M115). No preload/session change (M117). No onload
  change (M119). No combined server (M122, next).

## §4. Gates (§5 of the eval)

- BiDi gate (Puppeteer): sync-fire (main handler
  observable inside the SAME sandbox evaluate),
  stopPropagation stops the sandbox bubble mid-walk,
  preventDefault flips `dispatchEvent` to `false` and
  suppresses the default action exactly once, window
  sync, IDL-set `on*` (probe §2.1's outcome — assert
  the PROVEN behavior, whichever way the probe went),
  order assertion for the §3.2 decision. Kept as a
  permanent regression.
- Raw BiDi gate: the same assertions at the protocol
  level (evaluate in a sandbox, read the shared-DOM
  observable in the same evaluate; `dispatchEvent`
  return value through `script.evaluate`).
- Engine tests in `sandbox_realms.rs`: merged-walk
  unit tests (stop/prevent feedback, order,
  once-semantics across the merge — a `once` main
  listener must fire exactly once even though two
  runtimes touch the walk).
- No CDP-side gate (CDP evaluate is main-realm only;
  the behavior is BiDi-observable; the CDP path is
  covered by the battery + regressions).

## §5. Verification tallies (expected)

- Builds debug + release: exit 0; warnings = the same 3
  pre-existing (`bindings.rs:893/914`,
  `observer.rs:215`).
- Battery: default **1557**, realtext **1577**,
  nodefault **1557**, stub **52** (plus exactly the new
  engine-test delta, if any), TND **73/47**, fuzz
  **2000/2000**, M11 ✓✓, cross-check **4816/47** + the
  same delta. **Step 1 (§3.1) must hold these numbers
  EXACTLY (zero delta) — it is a pure refactor.**
- Regressions **136 → 137** (the one new BiDi gate;
  raw gate goes in `run-raw.sh`, raw 13 → 14), Gate 3
  **23/23**, probes **11/11** both drivers, old probe
  **3/3** as-run.
- Suite: regressions 136 → 137.

## §6. Follow-ups (named, not authorized)

- Shared listener registry (global registration order
  across realms — the expensive alternative to the
  §3.2 order decision).
- Combined CDP+BiDi server (M122 — the next chain
  item, after this one).
- Per-name gates for the other 23 window-reflecting
  names (M119 §6).
- `frameset.onload` (M119 §6).

## §7. [PARENT — to be written by the parent agent]

## §8. Logs

- Builder logs: `~/workspace/m121-logs/` — NEVER in
  `m121-logs-v/`.
- Parent logs: `~/workspace/m121-logs-v/`.
- Copy ALL suite drivers from `~/workspace/m120-logs-v/`
  and update the hardcoded `L=` in EVERY one to
  `~/workspace/m121-logs` (builder) / `~/workspace/m121-logs-v`
  (parent) FIRST — NOTE: the M120 parent drivers' `L=`
  line is `L=$HOME/workspace/m120-logs-v` (it already
  ends in `-v`); the sed pattern must match the FULL old
  value `m120-logs-v`, not the `m120-logs` prefix (the
  M119 parent lesson: matching the prefix produces
  `m121-logs-v-v`). Then diff all of them against the
  previous milestone's before the first run.
- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates. Run suites
  SEQUENTIALLY; never start a second full cargo run beside a
  live one. All workspace battery runs use `--no-fail-fast`.
