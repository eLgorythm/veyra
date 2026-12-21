# M112 — deferred cross-realm inline dispatch for ALL dispatch paths: evaluation

## §0. What this milestone is

M111's deferred drain — an inline (`on*`) handler dispatched from a
sandbox realm runs in the main realm at the end of the BiDi command —
worked ONLY for `Node.prototype.dispatchEvent()`. Testing Veyra proved
it (TEST_RESULTS.md §8 Finding 1): an inline `onclick` dispatched
from a sandbox via `.click()` NEVER ran — not synchronously, not
deferred, not on later commands, timer ticks, idle, navigation, or
engine-level input. Root cause (parent audit): the drain entry was
queued in exactly ONE place, `dispatch_event_at_node`, and the
fresh-event path `dispatch_js_event` — used by `.click()`,
focus/blur, change/input, reset, and engine input — never queued.
M112 hoists the queueing into one helper called by BOTH dispatch
paths, so the M111 deferred contract holds for every way a page can
dispatch an event. The drain sites, the drain replay, and the
deferred contract itself are unchanged.

## §1. What shipped

### §1.1 One queueing helper — `crates/veyra-js/src/events.rs`

- `queue_inline_dispatch(state, target, event_type, bubbles,
  cancelable)` (new, private): the exact block formerly inline in
  `dispatch_event_at_node` — guard (`!is_document_realm`), one
  `PendingInlineDispatch` pushed into
  `SharedDocState::pending_inline_dispatches`. One entry per
  dispatch, not per node.
- `dispatch_js_event` calls it before `run_propagation_walk`.
  `dispatch_event_at_node` calls it (replacing the inline block).
  The two paths are disjoint (`dispatch_event_at_node` calls
  `run_propagation_walk` directly, never `dispatch_js_event`), so a
  dispatch can never queue twice.
- No change to `PendingInlineDispatch`, the drain sites
  (`lib.rs`: `after_js_for_in_realm`, the three `_in_realm` entry
  points), `dispatch_event_for_drain`, `sync_inline_handler_for_dispatch`,
  or the `run_phase` snapshot skip.

### §1.2 Engine tests — `crates/veyra-engine-api/tests/sandbox_realms.rs` (11 tests)

Three new tests (§4.3), fixture `HTML_CLICK` (button `#b` with
inline `onclick="document.title='handled'"`, plain `#c`, counting
`#d` with `onclick="window.__n = (window.__n || 0) + 1"`):
1. `sandbox_click_runs_inline_handler_in_main_deferred` — sandbox
   `.click()` on `#b`: title read INSIDE the sandbox evaluate is
   still "Defer Fixture" (not synchronous); the NEXT main evaluate
   reads "handled".
2. `sandbox_click_exactly_once_over_two_clicks` — two sandbox
   clicks on `#d` run the counting handler exactly twice
   (`__n == 2` on two consecutive main reads — the replay does not
   re-queue).
3. `sandbox_click_main_listener_fires_deferred_not_synchronously`
   — see §2.2 for why this pins deferred listener fire instead of
   the plan's "stays silent".

Existing test 6 (`sandbox_dispatch_runs_inline_handler_in_main`)
untouched, still green — the helper refactor did not break the old
`dispatchEvent` path.

### §1.3 Regressions glob — `~/workspace/m112-logs/run-regressions.sh`

The `testcap-*.mjs` loop: the three Testing Veyra capability gates
(`testcap-sandbox-deferred-handlers-bidi`, `testcap-sandbox-observer-bidi`,
`testcap-select-onchange-bidi`) join as permanent regressions.
Expected count 125 → 128. No other driver changes (diff vs
`m111-logs-v` is only `L=` + this loop).

## §2. Deviations from the plan (all with reasons)

### §2.1 Gate (8a) FAILS after the fix — the gate encodes the bug, not the engine

The adopted gate (§4.1) run unchanged: **4/5, exit 1**. (7a) ✓,
**(7b) ✓ — the Finding 1 bug is fixed**, (8b) ✓, (iso) ✓, but
**(8a) ✗: `__fired: true`**. The gate was NOT edited (per plan §4.1:
an assertion needing change is a finding, not a fix-up). This is
that finding.

Mechanism (proven by a throwaway probe, `probe-m112-listener-drain.mjs`,
run in the client dir and deleted after; outputs in §4.1 note):
the drain replay runs the FULL main walk by design (M111 eval §1.7/
§2.9.1: "its listeners AND inline handlers, against the main
global") — which is also the web model (one DOM, one event: a
listener registered in the main realm fires on a dispatch from any
realm). The probe's listener mutates shared DOM (`document.title`)
so the sandbox command itself can observe sync-silence:
1. title inside the sandbox evaluate after `.click()`: `"Probe
   Fixture"` — the listener did NOT fire synchronously in the
   sandbox walk (the sync-silence half of (8a)'s intent HOLDS);
2. main title after the next command: `"fired-1"`, `__n == 1` —
   the listener fired exactly once in the deferred drain replay;
3. `__n` still 1 on a second main read — no re-queue.

Gate (8a) reads `window.__fired` via `page.evaluate` — a BiDi
command that drains FIRST — so it measures post-drain state while
expecting pre-drain silence. That expectation only ever held because
the drain never ran (the bug itself). It is unobservable through
BiDi any other way: every main read drains first.

Recommended parent decision (NOT taken here): correct the gate by
splitting (8a) into sync-silence (shared-DOM probe inside the
sandbox command, as in the throwaway probe above) plus deferred-fire
(expecting `true` after the next command). The alternative — narrowing
the drain replay to inline handlers only — was rejected here: it
contradicts M111's documented full-walk design, contradicts the web
model (main listeners would NEVER fire on sandbox dispatches), and
would need a new replay mode in `run_phase`. The M111 eval §6 line
("main-registered `addEventListener` on sandbox dispatch do NOT
fire") is the sloppy half of this story: it holds for the sandbox
walk, not for the deferred replay.

### §2.2 Engine test 3 deviates from plan §4.3.3, for the same reason

The plan's test 3 ("main reads flag `false` after the drain") encodes
the same wrong expectation as gate (8a): a main read drains first,
so the flag is `true` by the time it is read. The test as written
pins the true, observable semantics instead — listener silent
synchronously (shared-DOM title read inside the sandbox evaluate),
fires exactly once in the deferred drain (main reads `fired-1` /
`__n == 1`, still 1 on a second read). Same reasoning as §2.1;
same parent decision pending for the gate.

### §2.3 Engine input path DOES call `after_js_for` (plan §2.3 finding)

Verified, not assumed: `Engine::dispatch_event` (`lib.rs:2926`)
calls `runtime.dispatch_event(...)` then `self.after_js()` (line
2933); `after_js` → `after_js_for` → `after_js_for_in_realm`,
which drains at the top (line 1812). `dispatch_click` (line 2938)
delegates to `dispatch_event`. So a queued sandbox dispatch ALSO
drains after an engine input event (e.g. `page.click`), not only
at the next BiDi command — a stronger guarantee than the documented
contract, and consistent with the M111 drain-probe's control (a
main `page.click` after a sandbox click would have drained, had
anything been queued — nothing was, pre-M112). No code change
needed; recorded here.

### §2.4 No other deviations

No changes to drain sites, replay, contract, or window dispatch
(still unqueued, §6). The three pre-existing `cargo check`
warnings in `veyra-js` (`bindings.rs:884, 905`, `observer.rs:215`,
unused `mut` — M111 code) are untouched.

## §3. Gates

### §3.1 BiDi — `testcap-sandbox-deferred-handlers-bidi.mjs` (UNCHANGED)

**4/5, exit 1** — see §2.1. (7a) ✓ handler NOT synchronous inside
the sandbox evaluate; **(7b) ✓ deferred handler ran after the
command (the Finding 1 bug is FIXED)**; (8a) ✗ `__fired: true`
(gate encodes the bug — parent decision pending); (8b) ✓ control
fires on main dispatch; (iso) ✓ sandbox sees no main globals.
Log: `~/workspace/m112-logs/gate1-bidi.log`. The script was not
modified (sha unchanged from the testing run — see §5 note).

## §4. Engine unit tests — `crates/veyra-engine-api/tests/sandbox_realms.rs` (11 tests)

**11/11 passed** — the file grew from 8 tests to 11. Neighbours:
`inline_scope_chain` 9/9, `inline_handlers` 7/7, `readystate` 4/4,
`exceptions` 5/5, `bidi_locate_nodes` 14/14. BiDi lib 81/81.

1–8. The M111 tests, untouched, all green (test 6 pins the helper
    refactor didn't break the `dispatchEvent` path).
9. `sandbox_click_runs_inline_handler_in_main_deferred` — sandbox
   `.click()` runs the inline `onclick` in main, deferred (§1.2).
10. `sandbox_click_exactly_once_over_two_clicks` — two clicks,
    exactly two handler runs, no re-queue (§1.2).
11. `sandbox_click_main_listener_fires_deferred_not_synchronously`
    — listener silent in the sandbox walk, fires exactly once in
    the drain (§2.2).

## §5. Battery / regressions / raw / gate3 / probes

**Battery** (`run-battery.sh --no-fail-fast`, 2026-11-21 18:05–18:33 WIB):

| phase | passed | failed | M111 baseline |
|---|---|---|---|
| default | 1529 | 0 | 1526/0 (+3: the new `sandbox_realms` tests) |
| realtext | 1549 | 0 | 1546/0 (+3) |
| nodefault | 1529 | 0 | 1526/0 (+3) |
| stub | 52 | 0 | 52/0 (unchanged) |
| true-nodefault (TND) | 73 | 47 | 73/47 (unchanged; failing binaries identical to M111: `bidi_locate_nodes` 3/10, `hit_test` 2/2, `keyboard` 0/14, `multitab` 0/12, `touch` 0/9; raw-grep and paired counts agree) |
| fuzz | 2000/2000, 0 panics | slowest 15,484 µs (cold iteration #0) | 2000/2000 |
| M11 style | ✓ | — | ✓ |
| M11 geometry | ✓ | — | ✓ |

Cross-check: **4732/47** (= 1529 + 1549 + 1529 + 52 + 73 passed
/ TND failures; M111 was 4723/47 — the +9 is exactly 3 + 3 + 3,
the new-test count, nothing else). Suite **139 → 142** (3 new
`sandbox_realms` tests).

**Regressions** (`run-regressions.sh`): **127/128, 1 failure** —
the ONLY failure is the adopted gate itself,
`testcap-sandbox-deferred-handlers-bidi.mjs`, failing ONLY on
(8a) (see §2.1). The other two testcap gates pass (observer 4/4,
select 9/9); the M111 BiDi gate 7/7 + CDP gate 5/5 stay green;
the M107 second-nav and M105 await gates stay green.

**Raw** (`run-raw.sh`): **11/11**.

**Gate 3** (`run-gate3.sh`): **23/23**.

**Probes**: modern 11/11 on BOTH drivers (inside regressions,
`firstFailure: null` on all 22 site runs). Old probe (Wikipedia,
Playwright): PASS as-run (goto 8,621 ms, bodyChars 146,729,
exit 0).

**Code changed**: exactly two `.rs` files — `crates/veyra-js/src/
events.rs` (the helper + two call sites) and `crates/veyra-engine-api/
tests/sandbox_realms.rs` (3 new tests). The adopted gate script was
never modified (mtime predates this milestone; only read + executed).
The three pre-existing `cargo check` warnings in `veyra-js`
(`bindings.rs:884, 905`, `observer.rs:215`) are untouched.

## §6. Follow-ups (named, not authorized)

- **Gate (8a) correction** (§2.1): split into sync-silence
  (shared-DOM probe inside the sandbox command) + deferred-fire
  (expect `true` after the next command). Parent decision pending;
  the alternative (narrow the replay to inline handlers only) was
  rejected here for the reasons in §2.1.
- **M111 eval §6 wording**: "main-registered `addEventListener`
  on sandbox dispatch do NOT fire" needs the qualifier "in the
  sandbox walk" — the deferred replay DOES fire them.
- **Window dispatch from a sandbox realm** (`dispatch_event_at_window`
  has no queueing — plan §2.4).
- **`stopPropagation` / `preventDefault` feedback** into the sandbox
  walk (M111 limitation, unchanged).
- **Synchronous cross-realm delivery** (needs the
  `Rc<RefCell<BoaRuntime>>` TabJs refactor — M111 §2.9).
- **Timer-clock staleness** (M111 §2.7 — unrelated to the drain).

## §7. Parent verification (parent only)

Parent ran the full §5 chain independently on the builder's
final tree (own builds, own gates, own battery/regressions/
raw/gate3/probes; logs in `~/workspace/m112-logs-v/`).
**Verdict: GREEN. M112 DONE.**

- **Builds**: debug + release `cargo build --offline`, both
  exit 0. The 3 `unused mut` warnings (`bindings.rs:884, 905`,
  `observer.rs:215`) are pre-existing M111 code, untouched by
  this milestone (parent confirmed by touching `events.rs`
  and re-checking: no warning names `events.rs`).
- **Gate 1 BiDi as-is** (`testcap-sandbox-deferred-handlers-bidi.mjs`,
  run UNCHANGED first): 4/5, exit 1 — (7a) ✓, **(7b) ✓ (the
  Finding 1 bug is FIXED)**, (8a) ✗ `__fired: true`, (8b) ✓,
  (iso) ✓. Identical to the builder's run.
- **Gate 1 BiDi corrected** (see the (8a) adjudication below):
  **6/6, exit 0**.
- **Engine tests**: `sandbox_realms` 11/11, `inline_scope_chain`
  9/9, `inline_handlers` 7/7, `readystate` 4/4, `exceptions`
  5/5, `bidi_locate_nodes` 14/14; BiDi lib 81/81. Suite
  **139 → 142**.
- **Battery** (parent run, 18:52–19:20 WIB): default **1529/0**,
  realtext **1549/0**, nodefault **1529/0**, stub **52/0**, TND
  **73/47** (raw-grep AND paired-incl-lib agree; failing
  binaries identical to M111: 3/10, 2/2, 0/14, 0/12, 0/9),
  fuzz **2000/2000** (0 panics; slowest 14,451 µs, cold #0),
  M11 style ✓ geometry ✓. Cross-check **4732/47** (M111:
  4723/47 — the +9 is exactly the 3 new tests × 3 phases).
- **Regressions 128/128, raw 11/11, Gate 3 23/23** — exact
  match with the builder (128 = 125 + the 3 testcap scripts).
- **Probes**: modern 11/11 both drivers (inside regressions,
  `firstFailure: null` on all 22 site runs); old probe
  Wikipedia PASS as-run (goto 8,287 ms, bodyChars 146,731,
  exit 0).

**Code reads (parent)**: `queue_inline_dispatch` (events.rs:42)
is the exact block that used to live inline in
`dispatch_event_at_node`, with the same `is_document_realm`
guard; `dispatch_js_event` calls it before building the event
(line 88), `dispatch_event_at_node` calls it in place of the
inline block (line 145). The two paths are disjoint
(`dispatch_event_at_node` calls `run_propagation_walk`
directly, never `dispatch_js_event`), so no dispatch can
double-queue. The drain replay (`dispatch_event_for_drain`,
runtime.rs:3107) calls `dispatch_js_event` on the MAIN runtime,
so the guard makes re-queueing impossible by construction —
and the exactly-once engine test proves it behaviourally.
The §2.3 engine-input finding is VERIFIED at the code level:
`Engine::dispatch_event` (lib.rs:2926) calls `self.after_js()`
after dispatching, and `after_js` → `after_js_for` →
`after_js_for_in_realm` drains at the top — so a queued
sandbox dispatch also drains after an engine input event,
stronger than the documented contract, no code change.

**Deviations — all ACCEPTED**:

- **§2.1 gate (8a)**: the gate's expectation was wrong, not
  the engine. Parent proved it with its OWN throwaway probe
  (`m112-8a-probe.mjs`, run in the client dir, deleted after):
  title inside the sandbox evaluate after `.click()` stays
  "Probe Fixture" (main listener silent synchronously — the
  valid half of (8a) HOLDS); title after the next command is
  "fired-1" with `__n == 1` (listener fires exactly once in
  the deferred drain); second read still "fired-1" / 1 (no
  re-queue). The drain replay runs the FULL main walk by M111
  design (the `dispatch_event_for_drain` doc comment:
  "the main realm's listeners AND inline handlers fire") and
  by the web model (in main, the same click fires both). Gate
  (8a) read the flag via `page.evaluate`, a command that
  drains FIRST — it measured post-drain state while expecting
  pre-drain silence, an expectation that only ever held
  because the drain never ran (the bug itself). The parent
  corrected the gate: (8a) → (8a-sync) silence inside the
  sandbox evaluate + (8a-deferred) fires after the drain;
  re-run 6/6, exit 0; regressions 128/128 with the corrected
  gate. The correction is sent back to the Testing Veyra chat
  for confirmation and a matrix update. The M111 eval §6
  wording got the same qualifier ("in the sandbox walk") from
  the parent.
- **§2.2 engine test 3**: same reasoning — the plan's §4.3.3
  expectation ("stays silent after the drain") is unobservable
  through BiDi (every main read drains first) and contradicts
  the documented full-walk replay. The test pins the true
  observable split instead. Accepted.
- **§2.3**: verified above; no code change, recorded.
- **§2.4**: agreed — no other deviations; window dispatch
  still unqueued, per plan §2.4.

**Nits for the record**: (1) The parent's first corrected-gate
run failed to compile — `titleInside` was already declared by
(7a); renamed to `titleInside8a`, re-run 6/6. A name collision,
not an engine issue. (2) The eval §5 claims the adopted gate
script's sha is unchanged "see §5 note", but no sha appears in
the eval — the parent's own as-is run (4/5, identical failure
shape) is the independent proof the script was unmodified
before the parent corrected it. Future builders: put the sha
in the log, not just in prose. (3) Both the builder's and the
parent's (8a) probes were throwaway scripts, deleted after use
— the durable evidence is the gate log (4/5 then 6/6) and the
three new engine tests.
