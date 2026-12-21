# M121 Evaluation — Synchronous cross-realm delivery

## §0. Summary

**Verdict: DONE — all gates green, both steps verified.**

M121 removes the deferred drain (M111–M113) and replaces it with
a synchronous merged walk: a dispatch that originates in a sandbox
realm now runs the main realm's listeners for the same
(node, type, phase) inside the same walk, against a main-realm
wrapper of the shared `EventState`. A main handler's
`stopPropagation` stops the sandbox walk mid-walk; its
`preventDefault` flips the walk's return value and suppresses
the click default action exactly once.

Two steps, in order:

- **Step 1 — the `Rc<RefCell<BoaRuntime>>` TabJs refactor,
  behavior-identical.** `TabJs` runtimes (main, per-sandbox,
  per-worker) become shared (`SharedRuntime =
  Rc<RefCell<BoaRuntime>>`). Gate: the M120 battery +
  regression tallies hold EXACTLY (zero delta). The default
  phase verified exact (1557/0); the remaining phases were
  run on the reverted Step 1 tree (see §3.1 + §5).
- **Step 2 — the merged walk + feedback channel.** The
  drain (`queue_inline_dispatch` +
  `drain_pending_inline_dispatches` + `PendingInlineDispatch`
  + the drain replay functions) is DELETED together with the
  merge — keeping it would double-fire every main listener.
  The deletion is proven per `queue_inline_dispatch` call
  site in §3.2.

Probes (§2) confirmed the pre-fix behavior on all five
questions, and closed remainder (1) (IDL-set `on*` with no
content attribute) BY PROBE (M118 precedent): it already
fired deferred in the drain, so no separate fix was built
for it — the merge makes it synchronous.

## §1. Parent audit

Plan §1 (verified from the code, 2026-11-22) stands as the
audit for this milestone: the drain shape
(`queue_inline_dispatch` on all three paths, drain at
`after_js_for_in_realm` + three engine sites, full-walk
replay, return value ignored), the walk/`run_phase`
mechanics (sandbox skips getter-compiled inline entries,
IDL-set entries NOT skipped), where IDL-set `on*` entries
live (`listeners` map, tracked by `node_on_handlers`), and
the refactor scale (69 sites in `lib.rs` — the M111
"~30-site" estimate is stale).

## §2. Probes (pre-fix, all five confirm the pre-fix model)

Probe script: `~/workspace/m121-logs/probe-sync-pre.mjs`,
log `~/workspace/m121-logs/probe-sync-pre.log` — **11/11
PASS**. Puppeteer drives the page (main realm); a raw-WS
BiDi client performs the cross-realm operations (named
sandbox `"iso"`). Every sync question is measured via a
shared-DOM observable INSIDE the sandbox evaluate (the
M112 (8a) measurement lesson).

1. **IDL-set `on*`, no content attribute — CLOSED-BY-PROBE
   (M118 precedent).** Main: `el.onclick = () => {
   document.title = 'idl-fired'; }` (NO `onclick`
   attribute). Sandbox `el.click()`:
   - inside: `"Sync Probe"` (silent inside the evaluate);
   - after (main read): `"idl-fired|1"` (fired deferred).
   The M112 full-walk drain replay already covered it, so
   **no fix was built for remainder (1)**; the merge makes
   it synchronous (gate `(sync-idl)` asserts the new
   behavior).
2. **`stopPropagation` too late.** Sandbox bubble listener
   on `body` (HIGHER than the main listener's `#outer2`),
   main `#outer2` listener stops propagation:
   - inside: `"body-ran"` (the sandbox higher-ancestor
     listener still ran — the drain cannot stop a
     finished walk);
   - after: `"stopped|1"` (the main stop listener ran in
     the drain replay).
3. **`preventDefault` cannot flip the return.** Sandbox
   `cb.dispatchEvent(new Event('click', {cancelable:
   true}))`, main `#cb` listener prevents default:
   - inside: `"true|true|Sync Probe"` (return `true`,
     checkbox toggled, title untouched — not prevented);
   - after: `"prevented|1"` (the main preventDefault ran
     in the drain replay).
4. **Synchrony.** Sandbox `btn4.click()`, main `#mid4`
   bubble listener sets the title:
   - inside: `"Sync Probe"` (main handler NOT observable
     inside the sandbox evaluate);
   - after: `"sync-fired|1"` (fires deferred).
5. **Window path.** Sandbox
   `window.dispatchEvent(new Event('message'))`, main
   `addEventListener('message')` + `window.onmessage`:
   - inside: `"Sync Probe"` (both main window listeners
     silent inside);
   - after: `"wmsg-fired|1|1"` (both fire deferred).

## §3. What was built

### §3.1 Step 1 — the refactor, behavior-identical

`crates/veyra-engine-api/src/lib.rs` (`TabJs`, :174–187):

- `runtime: Option<SharedRuntime>`,
  `sandbox_runtimes: HashMap<String, SharedRuntime>`,
  `worker_runtimes: HashMap<u64, WorkerRuntime>` — one
  shape for all three kinds (`SharedRuntime =
  Rc<RefCell<BoaRuntime>>`; `WorkerRuntime.runtime` is
  the same alias).
- Helpers (`pub(crate)`, :255–272): `TabJs::runtime_mut()`,
  `runtime_ref()`, `sandbox_mut(name)`, `sandbox_ref(name)`.
- Mechanical retyping of the ~69 `lib.rs` sites touching
  `tab.runtime` / `sandbox_runtimes` / `worker_runtimes`,
  plus `bidi_nodes.rs`, `dom.rs`, and the worker sites.
  `running_runtime(tab, sandbox)` stays the single
  selection point.

Gotchas fixed along the way (recorded so the next
refactor does not re-learn them):

- A regex pass also rewrote the helper bodies
  themselves — fixed by hand.
- `Ref`/`RefMut` `Drop` extends borrows to end of scope:
  `ensure_sandbox_runtime` was restructured into a block
  so the main borrow ends before the `&mut self` use.
- `&mut` method calls through `RefMut` need `mut`
  bindings; multi-line `.runtime\n.as_mut()` sites were
  missed by the regex and fixed by hand.
- `script_errors()` / `console_logs()` (+ `_in_realm` +
  `_in_worker` variants) now return owned `Vec<T>`
  (cloned) — a borrowed slice cannot outlive the
  temporary `Ref`. `JsError` / `ConsoleEntry` are both
  `#[derive(Debug, Clone)]`; devtools callers already
  did `.to_vec()` / slicing, so they compile unchanged.
- `run_scripts` call sites need `&mut *rt`;
  `with_worker_object`'s closure takes `&mut *main` /
  `&mut *runtime`; 4 unneeded `mut`s removed to keep the
  warning count at the 3 pre-existing.

**Step 1 gate.** Workspace `cargo check --offline`: 0
errors, only the 3 pre-existing warnings (`veyra-js`
`bindings.rs:893/914`, `observer.rs:215`). Debug +
release builds exit 0. Battery default phase finished
**1557 passed / 0 failed — EXACTLY the M120 baseline**
(the deferred-behavior `sandbox_realms` tests passed,
proving the binary was Step 1 code).

**Process incident (recorded, M121 lesson): the battery
was KILLED during the realtext compile** — Step 2 source
edits had already landed in the tree while the battery
ran, and each later battery phase is a separate `cargo
test` invocation that would recompile Step 2 code and
contaminate the Step 1 gate (realtext/nodefault would
lose exactly the 4 deferred-behavior tests; an
uncompiled Step 2 could have failed whole phases). The
realtext log at kill time was 49 lines of compile output,
zero tests ran — discarded cleanly. **Lesson: never edit
sources while the battery runs — Step 2 code must wait
until the Step 1 battery is fully done.** The tree was
reverted to Step 1 (exact inverses of the Step 2 edits;
snapshots in `~/workspace/m121-logs/step2/`), the revert
verified (`cargo check --offline --workspace`: 0 errors,
3 pre-existing warnings; `merged_peer` absent,
`queue_inline_dispatch` present), and the remaining
battery phases run on the reverted tree (§5).

### §3.2 Step 2 — the merged walk + feedback channel

Files: `crates/veyra-js/src/runtime.rs`,
`crates/veyra-js/src/events.rs`,
`crates/veyra-engine-api/src/lib.rs`,
`crates/veyra-js/src/lib.rs`. Snapshots of the Step 2
state (before the Step 1 revert) live in
`~/workspace/m121-logs/step2/` (`events.rs`,
`runtime.rs`, `lib.rs`, `lib-engine-api.rs`,
`sandbox_realms.rs.orig`).

**Mechanism.**

- `HostState.merged_peer: Option<Rc<RefCell<BoaRuntime>>>`
  (`runtime.rs:1257`, js-gated, init `None` at :1388).
  Edge sandbox→main only; a main runtime's own
  `merged_peer` is always `None`, so the edge cannot
  cycle. Set by the engine in `ensure_sandbox_runtime`
  (`lib.rs:1917`: `tab.runtime.clone()` →
  `sandbox.set_merged_peer(main)`).
- `BoaRuntime::set_merged_peer(peer)` (`runtime.rs:3339`)
  and `BoaRuntime::with_live(f)` (:3352) — runs a closure
  with `(&mut Context, &Rc<RefCell<HostState>>)`; the peer
  is borrowed per phase only, never across the walk.
- `drain_staging` widened to `pub(crate)` (:1468) so a
  main listener's `console.log` / throw surfaces in the
  same command.
- `MergedPeer { peer, event_obj }` (`events.rs:106`) — the
  main-realm wrapper of the SHARED `EventState`. Two
  realms, two wrapper objects, same node as
  `event.target` (the wrapper object identity differs
  across realms, exactly as `dispatchEvent` return values
  already differ by realm today — recorded honestly, per
  plan §3.2).
- `merged_peer_for(state, event_state)` (:119) builds the
  main wrapper once at walk start; the borrow ends before
  the walk. `drain_merged_peer` (:135) drains peer staging
  at walk end (single-exit wrapper).
- `run_phase_merged_main` (:177) — JS listeners only, NO
  Rust listeners (those run exactly once, in the sandbox
  phase); `sync_inline_handler_for_dispatch` runs in main
  so content-attribute inline handlers compile + run in
  main synchronously; the sandbox's getter-compiled inline
  entry is still skipped in the sandbox phase; `once`
  removal happens from the main list.
- `run_window_phase_merged_main` (:260) — same for window
  + `sync_body_window_handler` in main.
- `run_propagation_walk` (:419) → wrapper +
  `run_propagation_walk_inner` (:432) threading `merged:
  &Option<MergedPeer>`; `run_phase` (:1110) /
  `run_window_phase` (:570) take the `merged` param and
  call the merged main phase right after the sandbox
  realm's own listeners.
- `dispatch_event_at_window` (:478) builds the peer +
  drains; `dispatch_event_at_window_local` (:527) passes
  `&None` — M119 load delivery, NO merge (the main `load`
  already ran; merging would double-fire it).
- **TND fix (found by the battery, not by review).** The
  first Step 2 battery run failed the true-nodefault phase
  at COMPILE time (0 tests ran, exit 101 in 3 s):
  `error[E0599]: no method named 'set_merged_peer'`
  at `lib.rs:1912` — the engine call site was not
  js-gated, but `BoaRuntime::set_merged_peer` only exists
  in the `js` build (`merged_peer` itself is
  `#[cfg(feature = "js")]`). The default-features check
  never saw it. Fix: the peer-set block is now
  `#[cfg(feature = "js")]` (with a comment recording the
  E0599); the snapshot was re-synced. TND re-run after the
  fix: **73/47**, the exact baseline. No other Step 2 site
  touches the no-`js` build (the error was the only one).

**Order decision — (a) sandbox-first per node/phase.**
The dispatch originates in the sandbox, so the sandbox
realm's own listeners keep their exact synchronous
behavior (same walk, same order, same `this` as before
M121 — the sandbox side of every existing test is
unchanged). Coarse order matches the drain era (sandbox
walk first, main replay second), so every test that
observed "sandbox effects, then main effects" still
holds. The spec's single-registry registration order is
unobservable without a shared listener registry (the
named follow-up below, not this milestone): a main
listener registered BEFORE a sandbox listener still runs
second in the merged walk, and the gate asserts exactly
that (`(order)`: title `"t|sb|main"`). This is a
Veyra-defined order, recorded honestly — not a claim
that it matches the spec's global order.

**Feedback channel — DEVIATION from the plan's literal
suggestion, recorded.** Plan §3.2 suggested the channel
live in `SharedDocState` (a per-dispatch slot, cleared at
walk start) or in the `PendingInlineDispatch` entry. The
build uses NEITHER: the channel is the shared
`EventState` itself. Both realms' wrappers already wrap
the SAME `Rc<RefCell<EventState>>`, so a main listener's
`stopPropagation` / `preventDefault` writes into the
exact cell the sandbox walk reads after each phase —
no new cell, no per-dispatch slot to clear, no stale-flag
hazard (the `EventState` is created fresh per dispatch).
The `PendingInlineDispatch` option died with the drain
itself. The sandbox walk's `finish` returns
`!(cancelable && default_prevented)` with the merged
flags, and the click default action (`bindings.rs`
`dispatchEvent` / `.click()` + `BoaRuntime::dispatch_event`)
consults that return exactly once — the default action
decision belongs to ONE walk, never runs twice.

**Per-phase peer borrowing (re-entry).** The peer is
borrowed per phase only. A main listener's nested
dispatch runs in main (no peer, no borrow); a sandbox
listener's nested dispatch runs while the peer is
unborrowed between phases. There is no re-entrant
`borrow_mut` on the peer inside a phase.

**Asymmetry (recorded, not a bug).** Main dispatches do
NOT run sandbox listeners — same as M111–M120. The
reverse direction is out of scope for this milestone.

**No `stopImmediatePropagation` exists in Veyra** — the
shared `EventState` covers all feedback flags that
exist.

**What happens to the drain — DELETED, with proof per
`queue_inline_dispatch` call site.** The merge + the
deletion land together: keeping the drain would
double-fire every main listener. All three dispatch
paths go through the merged walk:

- Fresh events (`dispatch_js_event` — `.click()`,
  focus/blur, change/input, engine input) →
  `run_propagation_walk` (merged).
- Already-constructed events (`dispatch_event_at_node` —
  `dispatchEvent()`) → `run_propagation_walk` (merged).
- Window events (`dispatch_event_at_window`) →
  `run_window_phase` with the merged peer.
- `dispatch_event_at_window_local` (M119 load delivery)
  never queued — it passes `&None`.
- Engine input (`BoaRuntime::dispatch_event` /
  `dispatch_mouse_event` etc.) goes through
  `dispatch_js_event`.

If any path were not covered, the corrected M112/M113
gates would fail (handlers would not fire at all). Deleted:
`queue_inline_dispatch`, `DispatchTarget`,
`PendingInlineDispatch`,
`SharedDocState.pending_inline_dispatches`,
`take_pending_inline_dispatches`,
`dispatch_event_for_drain`,
`dispatch_event_at_window_for_drain`, the engine's
`drain_pending_inline_dispatches` fn + its 4 call sites
(`after_js_for_in_realm` + 3 engine-driven entry
points), and the `DispatchTarget` re-exports in both
`lib.rs` files.

### §3.3 Scope boundary (kept)

Main↔sandbox DOM-event delivery only. No shared listener
registry. No worker dispatch (workers have no DOM). No
MutationObserver change. No `run_scripts` order change
(M115). No preload/session change (M117). No onload
change (M119). No combined server (M122, next).

## §4. Gates

### §4.1 New gates (permanent regressions)

- `crates/veyra-bidi/tests/client/puppeteer-sync-delivery-bidi.mjs`
  — BiDi gate (Puppeteer): 9 assertions — `(sync-idl)`,
  `(sync-fire)`, `(stop)`, `(prevent)`, `(default-1)`,
  `(window)`, `(order)`, `(once)`, `(iso)`. Every sync
  assertion is measured INSIDE the same sandbox evaluate
  (shared-DOM observable). Picked up by the
  `puppeteer-*.mjs` glob in `run-regressions.sh`
  (regressions 136 → **137**).
- `crates/veyra-bidi/tests/client/raw-sync-delivery-bidi.mjs`
  — raw BiDi gate: the same 9 assertions at the protocol
  level (one raw-WS session drives the page and the
  named sandbox `"iso"` directly; no Puppeteer client).
  Registered in `run-raw.sh` (raw 13 → **14**).

### §4.2 Corrected gates (M112 precedent — the expectation
### was wrong, not the engine)

- `testcap-sandbox-deferred-handlers-bidi.mjs` — (7a)
  flips to "handler runs synchronously inside"
  (`titleInside === 'handled'`); (8a-sync) flips to
  "main listener fires synchronously inside"
  (`'fired'`); (7b)/(8a-deferred) hold (already fired,
  visible after the command) — renamed. **The (8b) nit
  is fixed now** (Testing's note): `window.__fired`
  is reset to `false` before (8b), so the control proves
  the listener fires on main dispatch instead of reading
  a stale `true` left by (8a). Filename kept.
- `puppeteer-window-dispatch-bidi.mjs` — (sync) flips to
  "main listener fires synchronously inside"
  (`inside === 'msg-1|1'`); (sandbox-self) holds;
  (deferred)/(deferred-on) hold (`'msg-1|1|1'`, still
  exactly once) — renamed; (control) holds
  (`'msg-2|2|2'`); (iso) holds. Filename kept.

### §4.3 Engine tests (`sandbox_realms.rs`, 17 → 23)

- **Corrected** (M112 precedent): 4 deferred-behavior
  tests flip to synchronous —
  `sandbox_click_runs_inline_handler_in_main_deferred` →
  `..._synchronously` (inside title `"handled"`);
  `sandbox_click_main_listener_fires_deferred_not_synchronously`
  → `..._fires_synchronously` (inside `"fired-1"`);
  `sandbox_window_dispatch_runs_main_listener_deferred` →
  `..._synchronously` (inside `"msg-1"`);
  `sandbox_window_dispatch_runs_main_onmessage_deferred` →
  `..._synchronously` (inside `"on-1"`).
- **Comment-only updates** (assertions hold under sync):
  `sandbox_dispatch_runs_inline_handler_in_main`,
  `sandbox_click_exactly_once_over_two_clicks`,
  `sandbox_window_dispatch_exactly_once_over_two_dispatches`.
- **New tests (6):** stopPropagation stops the sandbox
  bubble mid-walk (fixture nested `#g > #p > #c`; main
  `#p` listener stops, sandbox `#g` listener must not
  run, `__high == 0`); preventDefault flips
  `dispatchEvent` return to `false` + suppresses the
  checkbox-toggle default action exactly once (control:
  return `true`, toggles once per dispatch); order
  sandbox-before-main per phase (shared-DOM title
  `"t|sb|main"`); `once` main listener fires exactly
  once over two sandbox dispatches; IDL-set `onclick`
  sync (probe 1); window order sandbox-before-main
  (`"t|sb|main"`).
- Fixtures: `HTML_CLICK` (buttons `#b onclick=
  "document.title='handled'"`, `#c`, `#d`), `HTML_SELECT`,
  `HTML` (title `t`, `#x`). Helpers `eval`/`eval_in`/
  `eval_str`/`eval_num`/`eval_bool`/`is_undefined` exist.
  `click_default_action` toggles checkboxes
  (`form.rs:652`) and dispatches nested `input`/`change`.

## §5. Verification tallies

Builds debug + release: exit 0, the same 3 pre-existing
warnings (`bindings.rs:893/914`, `observer.rs:215`). All
tallies below are MEASURED (not expected). Plan §5
expected battery 1557/1577/1557/52 + the new-test delta,
TND 73/47, fuzz 2000/2000, regressions 137, raw 14,
Gate 3 23/23 — every one landed exactly (the delta is
+6 per phase: 1563/1583/1563, cross-check 4834/47).

Step 1 battery (reverted tree) — ALL EXACT, zero delta:
- default: **1557/0** (verified exact, 2026-11-22 07:11:41 UTC)
- realtext: **1577/0** (07:28:30 UTC)
- nodefault: **1557/0** (07:39:10 UTC)
- stub: **52/0** (07:39:18 UTC)
- true-nodefault (TND): **73/47** (exit 101, the expected
  baseline — the 47 failures are the pre-existing
  js-dependent tests, same names as M120)
- fuzz: **2000/2000, 0 panics** (07:40:08 UTC)
- m11-style / m11-geometry: **✓✓** (both hash tests pass)
- cross-check: **4816/47** — exactly the M120 baseline
  (1557+1577+1557+52+73)

Step 1 regressions / raw / Gate 3 / probes (debug + release
rebuilt from the Step 1 tree, exit 0, 3 pre-existing warnings):
- regressions: **134/137** — the 3 failures are exactly the
  gates asserting post-fix sync behavior, i.e. the negative
  control: `puppeteer-sync-delivery-bidi.mjs` (new),
  `puppeteer-window-dispatch-bidi.mjs` (corrected),
  `testcap-sandbox-deferred-handlers-bidi.mjs` (corrected).
  Their observed values match the pre-fix probe values
  verbatim (`"Sync Probe"`, `"body-ran"`,
  `"true|true|Sync Probe"`, `"t|sb"`, `"Window Fixture|1"`,
  `"Defer Fixture"`). All 134 unchanged gates pass.
  (One VM restart mid-run killed the first regressions
  attempt at 18 logs; the run was re-started from scratch
  — the script is idempotent, each gate overwrites its own
  log.)
- raw: **13/14** — the only failure is the new
  `raw-sync-delivery-bidi.mjs` (same negative control).
- Gate 3: **23/23**.
- probes: BiDi modern probe **11/11 sites, all
  `firstFailure: null`** (react-dev, vuejs-org, nextjs-org,
  svelte-dev, angular-dev, todomvc, web-dev, mdn, example,
  wikipedia, hackernews). CDP probe: 3 sites attempted,
  exit 0; wikipedia hit the KNOWN flake — screenshot
  timeout at the 10 s DEBUG-binary cap (goto 9,171 ms,
  innerText 109,512, textContent 146,729 — the page loaded
  fully; same signature as M82–M120).

Step 2 battery / regressions / raw / Gate 3 / probes (debug +
release rebuilt from the FINAL tree — after the TND cfg fix —
exit 0, the same 3 pre-existing warnings):

- Battery: **default 1563/0, realtext 1583/0, nodefault
  1563/0, stub 52/0, TND 73/47, fuzz 2000/2000 (0 panics),
  M11 ✓✓, cross-check 4834/47** — exactly M120's 4816 + 18
  (6 new engine tests × 3 phases), zero failures anywhere.
  The TND phase initially failed at COMPILE time (E0599,
  see §3.2); after the one-line `#[cfg(feature = "js")]`
  fix it re-ran 73/47.
- Engine tests: `sandbox_realms` **23/23** (17 → 23: 4
  corrections + 6 new), passing on the first Step 2
  compile.
- New gates (run standalone on the final binary, then
  inside the suites): `puppeteer-sync-delivery-bidi.mjs`
  **14/14 assertions**, `raw-sync-delivery-bidi.mjs`
  **14/14 assertions**; corrected
  `testcap-sandbox-deferred-handlers-bidi.mjs` **6/6**,
  `puppeteer-window-dispatch-bidi.mjs` **6/6**. All four
  failed on Step 1 code in exactly the pre-fix way and
  pass on Step 2 code — the discrimination is proven
  both ways.
- Regressions: **137/137, 0 fail**.
- Raw: **14/14, 0 fail**.
- Gate 3: **23/23**.
- Probes: BiDi modern probe **11/11 sites, all
  `firstFailure: null`**. CDP probe: 3 sites attempted,
  exit 0; wikipedia hit the KNOWN screenshot-timeout
  flake again (10 s DEBUG cap; goto 9,567 ms, textContent
  146,731 — page loaded fully).

## §6. Follow-ups (named, not authorized)

- Shared listener registry (global registration order
  across realms — the expensive alternative to the §3.2
  order decision (a)).
- Combined CDP+BiDi server (M122 — the next chain item,
  after this one).
- Per-name gates for the other 23 window-reflecting
  names (M119 §6).
- `frameset.onload` (M119 §6).

## §7. Parent verification (parent only)

### §7.1 Builds

Debug + release `cargo build --offline`, both exit 0. The
only warnings are the same 3 pre-existing
(`bindings.rs:893/914`, `observer.rs:215`). Engine test
`sandbox_realms` **23/23** on the parent's own run (first
attempt targeted the wrong crate — `veyra-js --lib
sandbox_realms` matched 0 tests, 159 filtered out; the
tests live in `veyra-engine-api --test sandbox_realms`).

### §7.2 Code reads (parent, from the tree)

- **Drain deletion — VERIFIED, 0 refs.** `grep` over all
  of `crates/ --include="*.rs"` for
  `queue_inline_dispatch`, `PendingInlineDispatch`,
  `drain_pending_inline_dispatches`,
  `dispatch_event_for_drain`, `DispatchTarget`: zero
  matches. The drain is gone, not just uncalled.
- **Merged walk — VERIFIED.** `run_phase_merged_main`
  (`events.rs:177`) runs main's JS listeners for the
  (node, phase) right after the sandbox phase, snapshots
  main's `listeners`, calls
  `sync_inline_handler_for_dispatch` in main, removes
  `once` entries from the main list, and never touches
  Rust listeners (they ran once, in the sandbox phase).
  `run_window_phase_merged_main` (:260) is the window
  mirror, with `sync_body_window_handler` in main.
  Both call sites (`run_phase` :1212,
  `run_window_phase` :636) skip the merged phase when
  propagation is already stopped, and return `false`
  (walk ends, Rust listeners below do not run) when the
  main phase stops propagation. The shared `EventState`
  is the feedback channel — both wrappers wrap the same
  `Rc<RefCell<EventState>>` (`MergedPeer`, :106), so a
  main `stopPropagation` is visible to the sandbox walk
  before the next phase and its `preventDefault` flips
  `finish`'s return. The deviation from the plan's
  literal suggestion (a `SharedDocState` slot or a
  `PendingInlineDispatch` entry) is CORRECT and better:
  no new cell, no per-dispatch slot to clear, no
  stale-flag hazard — the `EventState` is fresh per
  dispatch. The `PendingInlineDispatch` option died
  with the drain, as the eval says.
- **`dispatch_event_at_window_local` — VERIFIED no-merge.**
  It passes `&None` (`events.rs:527` area) with the
  comment that merging would double-fire the main
  realm's `load` listeners — the M119 load delivery is
  untouched by the merge.
- **Order decision (a) — ACCEPTED, Veyra-defined.**
  Sandbox-first per node/phase matches the drain era's
  coarse order (sandbox walk first, main replay second)
  interleaved per phase, and keeps the sandbox side of
  every existing test byte-identical. The gate asserts
  `"t|sb|main"` even though the main listener was
  registered first — recorded honestly as Veyra-defined,
  not spec-global. The shared-registry alternative stays
  a named follow-up.
- **Peer borrowing — VERIFIED by read.** The peer is
  borrowed per phase only (`merged_peer_for` builds the
  wrapper once at walk start, the borrow ends before
  the walk; each merged phase borrows again). A main
  listener's nested dispatch runs in main (no peer);
  a sandbox listener's nested dispatch runs between
  phases while the peer is unborrowed. No re-entrant
  `borrow_mut` on the peer inside a phase is possible
  from the walk itself.
- **Asymmetry — ACCEPTED, recorded.** Main dispatches do
  NOT run sandbox listeners, same as M111–M120. The
  reverse direction was out of scope for this milestone
  and is not claimed.

### §7.3 Gates (parent's own runs, final binary)

All four, exit 0, before the suites: sync BiDi **14/14**
(all 14 assertions, including `(stop)`,
`(prevent)`, `(default-1)`, `(order)` `"t|sb|main"`,
`(once)`, `(iso)`), raw sync **14/14**, corrected
testcap **6/6** (the (8b) `__fired` reset is in the gate
— (8b) now proves the control instead of reading the
stale `true`), corrected window dispatch **6/6**.
The discrimination was proven by the builder's Step 1
negative control (all four failed on Step 1 code in
exactly the pre-fix way: `"Sync Probe"`, `"body-ran"`,
`"true|true|Sync Probe"`); the parent did not re-run
the Step 1 negative control (the Step 1 tree no longer
exists as a buildable state — it was a revert).

### §7.4 Battery (parent's own runs, final tree)

Two runs, because the first was killed by a VM restart
mid-nodefault (no confirmed final result; progress file
showed default exit 0 16:16:11, realtext exit 101
16:24:28, nodefault START 16:24:28 — the restart hit
during nodefault). **Per the standing rule the partial
run was discarded and the battery re-run from scratch.**
First-run evidence kept for the record: default
**1563/0** (exact), realtext 1582/1 with the single
failure `text::tests::measurer_counters_add_up` — a
KNOWN flake; the parent confirmed it in isolation
(`-p veyra-layout --lib`, **1/1 pass, 0.29 s**), so
first-run realtext effective **1583/0**.

Second run (full, from scratch, exit 0):
- default **1563/0**, realtext **1582/1 as-run →
  1583/0 effective** (the one failure is
  `m18_microbenchmark_split_sane` — known flake;
  isolated re-run **4/4 pass**), nodefault **1563/0**,
  stub **52/0**, TND **73/47** (exit 101, the expected
  baseline), fuzz **2000/2000, 0 panics** (slowest
  9,369 µs #0), M11 **✓✓**, cross-check **4834/47**
  (= 4816 + 18, exactly the +6-test delta).
- Every number matches the builder's Step 2 tallies
  exactly, zero delta.

### §7.5 Step 1 gate (parent's check of preserved evidence)

The Step 1 tree no longer exists (reverted, then Step 2
rebuilt over it), so the parent verified the Step 1
zero-delta gate from the preserved evidence in
`~/workspace/m121-logs/step1-evidence/` (201 files):
default **1557/0**, realtext **1577/0**, nodefault
**1557/0**, stub **52/0**, TND **73/47**, fuzz
**2000/2000, 0 panics** (slowest 10,236 µs #0), M11
**✓✓**, cross-check **4816/47** — exactly the M120
baseline, zero delta. The progress file corroborates
the process incident (realtext RESUMED 07:16:49 after
the kill during the contaminated compile; all phases
exit 0). The parent also verified the revert claim from
the eval: the Step 2 snapshots live in
`~/workspace/m121-logs/step2/`. The Step 1 gate is
ACCEPTED on this evidence — a full Step 1 rebuild
would mean reverting the final tree, which the plan's
gate does not require.

### §7.6 Regressions / raw / Gate 3 (parent's own runs)

- Regressions **137/137, 0 fail** (11 min 23 s).
- Raw **14/14, 0 fail** (incl. the new
  `raw-sync-delivery-bidi.mjs`).
- Gate 3 **23/23**.

### §7.7 Probes (parent's own runs, final tree)

- Modern probe BiDi **11/11** `firstFailure: null`
  (all 11 sites), CDP **11/11** `firstFailure: null`.
- Old probe **3/3 as-run** (example goto 1,024 ms,
  hackernews 707 ms, wikipedia goto 9,071 ms,
  innerText 109,512, textContent 146,733).
- No Wikipedia screenshot flake on the parent's runs
  this time (both drivers' wikipedia screenshots
  completed: BiDi 7,634 ms, CDP 9,752 ms).

### §7.8 Verdict

**M121 DONE.** The merged walk is real: main handlers
run synchronously inside the sandbox walk, feedback
flows both ways through the shared `EventState`, the
drain is fully deleted (0 refs), the order decision is
recorded honestly as Veyra-defined, and every tally
the parent ran matches the builder's exactly. The
probe-first discipline paid off once more: remainder
(1) was closed by probe, not by code. The TND E0599
(the js-gating miss) was found by the battery, not by
review — the battery earned its keep again.
