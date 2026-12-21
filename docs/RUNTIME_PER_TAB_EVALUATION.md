# M41 — Runtime JS per Tab: Evaluation

Status: **IMPLEMENTED — verification by the agent complete, parent verification pending (§7).**

## §1. Goal

M40 exposed that JavaScript state was **not** isolated across tabs: the engine held
one `js_runtime`, `setup_js` ran only on navigation, and `switch_to_tab` flipped
only the active index — so an evaluate or dispatch on tab A after tab B navigated
silently ran in B's runtime (the marker leaked across tabs; a CDP
`Input.dispatchTouchEvent` on the default tab after navigating the hasTouch tab
was a silent no-op). M41 gives **every tab its own `BoaRuntime`** plus its own
per-document engine state, so evaluate / callFunctionOn / serialize / dispatch /
geometry / style / network log / maxTouchPoints all resolve in the target tab's
state. Background-tab timers, rAF and MutationObservers keep running (the actor
tick ticks every live runtime). Closing a tab drops its runtime.

Contract: `docs/M41_PLAN.md` (approved by El 2026-11-09 10:06 WIB, "Gas M41 — build").

## §2. Design as built

### §2.1 `TabJs` — one struct per tab (`crates/veyra-engine-api/src/lib.rs`)

```rust
pub(crate) struct TabJs {
    runtime: Option<BoaRuntime>,
    dom_registry: DomRegistry,
    geometry_map: Rc<RefCell<HashMap<usize, LayoutRect>>>,
    style_snapshot: Rc<RefCell<HashMap<usize, Rc<ComputedStyle>>>>,
    active_touches: HashMap<i64, ActiveTouch>,
    scripts_run: bool,
    network_log: NetworkLog,
    current_loader_id: String,
    network_sink: Rc<RefCell<Vec<NetworkFetchRecord>>>,
    max_touch_points: u32,
    js_setup_errors: Vec<JsError>,
}
```

`Engine` holds `js_runtimes: HashMap<u64, TabJs>` keyed by tab id, replacing the
11 former per-document fields (`js_runtime`, `dom_registry`, `geometry_map`,
`style_snapshot`, `scripts_run`, `active_touches`, `network_log`,
`current_loader_id`, `network_hook_records`, `max_touch_points`,
`js_setup_errors`). `TabJs::new_empty()` mints a loader id (matching the old
`Engine::new` behaviour).

Stays global (plan §3.8): `http_client`, `resource_loader`, `image_cache`,
`fetched_sheets`/`script_sources`, style/layout/paint/compositor engines,
viewport / color scheme / reduced motion, `loaded_resources` /
`resource_errors` / `last_http_status` (transient per navigation),
`pending_loader_id` (serialized commands), `init_scripts` (M21 deviation —
still global, per plan §8).

### §2.2 Accessors

- `tab_js()` — the ACTIVE tab's entry, created lazily.
- `tab_js_for(id)` — the given tab's entry, created lazily (calls
  `setup_js_for`; inserts an empty entry for a nonexistent id as a harmless
  fallback).
- `tab_js_ref(id)` — read-only `Option<&TabJs>` (no creation).
- `drop_tab_js(id)` — removes the entry (safe for a tab with no entry).
- `current_loader_id(&self)` — the active tab's loader id, `""` when the tab
  has no entry yet (the old field-read method is deleted).
- `close_tab(id) -> bool` — see §3 D3: closes the browser tab AND drops the
  `TabJs` when closed; `false` (last-tab guard / unknown id) drops nothing.

### §2.3 `setup_js_for(tab_id)` — two-phase (deviation D2)

Phase 1 borrows `self.browser.tabs()` immutably only, builds
`BoaRuntime::new(doc)` from the tab's document, and clones the doc URL/root.
A tab with no document inserts an empty entry and returns (the old `None`
behaviour). Phase 2 removes the old entry, preserves
`(network_log, current_loader_id, max_touch_points)` across a re-navigation
replacement, builds a fresh `TabJs`, installs the hooks capturing the TAB's
Rcs (fetch hook → the tab's network sink; module hook; layout hook → the
tab's geometry map; style hook → the tab's style snapshot; hit-test hook →
the tab's geometry map + the cloned doc root), forwards that tab's viewport
and max touch points, and inserts the entry. A construction error lands in
that tab's `js_setup_errors`.

`run_scripts` uses the active tab's runtime + `scripts_run` guard, and the
global `init_scripts` (unchanged). `layout_with_measurer` refreshes the
ACTIVE tab's geometry map; `computed_styles` uses the active tab's style
snapshot; `elements_from_point` clones the active tab's map Rc first.

### §2.4 Tick — every live runtime (actor + engine)

`Engine::tick_js` collects the `js_runtimes` keys, sorts ascending, ticks
EVERY live runtime, then runs `after_js_for(id)` per tab. It does NOT switch
the active tab. A tab with no entry has no timers — ticking iterates existing
entries only (no lazy creation). `after_js()` = `after_js_for(active_id)`
with `get_mut` (no creation). The actor tick branch (`RecvTimeoutError::Timeout`)
ticks all runtimes, then collects tab ids first and calls
`broadcast_network_events` per tab, which now drains
`take_network_events_for(target_id)` — the old `take_network_events()` would
have broadcast another tab's events under this target's id.

### §2.5 Routing — actor, server, BiDi

- `EngineCommand::SetTouchEmulation` gains `target_id: u64`;
  `EngineActor::set_touch_emulation(target_id, enabled, max)` calls
  `engine.set_touch_emulation_for(target_id, …)`. The server
  `Emulation.setTouchEmulationEnabled` arm resolves the session target via
  `require_target(&session_key)` and passes it through (pre-M41 the arm had
  no target and wrote the engine-global count).
- `EngineCommand::CloseTarget` now calls `engine.close_tab(target_id)` (D3);
  `Target.disposeBrowserContext` closes via the same path, so its tabs' runtimes
  die too.
- `GetResponseBody` needed no change: the arm already switches to the target
  first, so the active-tab wrapper reads the right tab.
- `dispatch_touch_event`: the inner `dispatch` closure uses
  `engine.tab_js().runtime`; `lists_for` takes the touches map as a
  parameter (it takes `&Self`).
- `dom.rs`: all `self.js_runtime` → `self.tab_js().runtime` (5 sites),
  all `self.dom_registry` → `self.tab_js().dom_registry` (7 sites).
- BiDi: no change needed — `addPreloadScript` stays global (plan §9 risk,
  recorded), and BiDi has no network events (M39).

### §2.6 Wrappers kept for compatibility

`take_network_events()` → `take_network_events_for(active_id)`;
`get_response_body(id)` → `get_response_body_for(active_id, id)`
(no entry → `"unknown request id"`);
`set_touch_emulation(enabled, max)` → `set_touch_emulation_for(active_id, …)`.
`begin_navigation` writes the loader id + clears the log into the active
tab's entry WITHOUT creating a runtime (a fresh empty entry when none exists,
so `setup_js_for` preserves it). `load_html` keeps its explicit
`network_log.clear()` via `get_mut` (no creation).

## §3. Deviations from the plan

- **D1 — `TabJs.runtime` is `Option<BoaRuntime>`, not plain `BoaRuntime`.**
  The plan §3.3 wrote a plain runtime, but the old code's `None` behaviour
  (failed construction, document-less tabs) must survive. The option is the
  minimal faithful form.
- **D2 — `setup_js_for` is two-phase and preserves three fields.**
  The plan did not spell out the borrow shape or the preservation set. Phase 1
  (immutable browser borrow, build the runtime) + phase 2 (replace the entry)
  is forced by the borrow checker. Preserved across a re-navigation replacement:
  `network_log` (already cleared by the caller), `current_loader_id` (set by
  `begin_navigation` before setup runs), `max_touch_points` (set by the session
  before navigation). Everything else resets.
- **D3 — `Engine::close_tab(tab_id) -> bool` added (not in the plan §3).**
  The plan routed the drop through the actor's CloseTarget arm only. But the
  engine test `timer_does_not_fire_after_close` (and any direct
  `browser_mut().close_tab` caller — `tests/navigation.rs:73` does it too)
  would have leaked the closed tab's runtime: `tick_js` keeps firing its
  interval. `Engine::close_tab` is now the single entry point for closing a
  tab (close the browser tab + drop the `TabJs` when closed); the actor arm
  uses it. `drop_tab_js` stays as the low-level primitive.
- **D4 — `set_max_script_bytes` forwards to ALL live runtimes.**
  The plan named only `apply_viewport` for the all-runtimes forward. The
  script-bytes cap is the same class of latent bug (a per-runtime Cell set
  once at setup would go stale for tabs created later); fixed the same way.
  Noted here, not hidden.
- **D5 — Object ids are per-runtime counters that start at the same value.**
  Two runtimes run the identical install + load-script sequence, so A's
  `document.body` and B's `document.body` can share a numeric id. That is
  correct by design: each runtime has its own `__veyra_refs`, and CDP
  resolves objectIds inside one target's runtime only — resolution is
  per-tab, numeric uniqueness was never a property. The test
  `object_ids_are_per_tab` was rewritten to prove resolution isolation (an
  id minted on A only, via an evaluate B never runs, must not resolve on B)
  instead of asserting numeric inequality.
- **D6 — `navigate` / `load_html` no longer call `dom_registry.clear()`.**
  The fresh registry comes from `setup_js_for` replacing the entry; the
  explicit clears were redundant. Behaviour-preserving.
- **D7 — Compile-only adjustments, no behaviour change.**
  `navigate_network` scopes the `http_client` borrow into its own block (the
  old code used disjoint field access; `tab_js()` borrows all of `self`);
  `elements_from_point` binds the hit list to a local first (tail-expression
  borrow); `dom.rs` multi-line `self.js_runtime` / `self.dom_registry`
  chains needed line-aware edits.

## §4. Tests

New tests (all green; see §6 for the battery):

- `crates/veyra-js/tests/two_runtimes.rs` (3): two bare `BoaRuntime`s do not
  share globals, listeners, or timers. (A bare runtime does not run the
  document's `<script>` tags — the engine's `run_scripts` does that — so
  state is set with `eval` here.)
- `crates/veyra-engine-api/tests/multitab.rs` (12): `marker_isolated_between_tabs`,
  `two_runtimes_are_independent`, `dispatch_isolated_between_tabs`,
  `timer_fires_on_background_tab`, `timer_does_not_fire_after_close`,
  `max_touch_points_per_tab`, `console_logs_per_tab`,
  `object_ids_are_per_tab` (D5), `geometry_isolated_between_tabs`,
  `lazy_runtime_for_blank_tab`, `scripts_run_once_per_tab`,
  `close_tab_drops_runtime` (D3).
- `crates/veyra-devtools/tests/integration.rs` (+6): `multitab_evaluate_isolated`,
  `multitab_dispatch_mouse_event_isolated`, `multitab_emulation_per_target`,
  `multitab_get_response_body_per_target`, `multitab_close_target_stops_timer`
  (a `setInterval` that `fetch()`es `/ping` every 50 ms; the fixture server
  counts the pings — after `Target.closeTarget` the count freezes),
  `multitab_get_browser_contexts_consistent`.

## §5. Gates

Both gates are NEW (plan §5) and green on the first run each.

### Gate 1 — `playwright-multitab.mjs` (Playwright over CDP)

`{"ok":true,"markerA":"tab-A","markerB":"tab-B","clicksA":1,"clicksB":1,"n1":8,"n2":14}`

- Markers per tab (A='tab-A', B='tab-B'); maxTouchPoints 0 vs 1.
- `locator('#btn').click()` on A after B navigated → A clicks 1, B clicks 0.
- Background timer: A's `__n` grows 8 → 14 while only B is touched.
- `page.touchscreen.tap(100, 50)` on B → B clicks 1, A stays 1.

### Gate 2 — `cdp-multitab.mjs` (raw CDP)

`{"ok":true}` — all six steps:

- Evaluate isolation (1=tab-A, 2=tab-B; still 1=tab-A after 2 navigates to /c).
- `Input.dispatchTouchEvent` to target 1 AFTER target 2 navigated — the exact
  M40 probe that silently no-op'd — now 1=(ts 1, te 1, clicks 1) and
  2=(0, 0, 0).
- Background timer: target 1 `__fired=true`, `__n=10` while target 2 is active.
- `getResponseBody` per target (BODY-A vs BODY-B; cross-target requestId errors).
- `Target.closeTarget` drops the tab (leaves `/json/list`; a fresh target sees
  no leaked `__marker` / `__fired`).

### Regressions (all byte-identical to M40)

Gate 1: `playwright-dom-mo` (`{"ok":true,"text":"Target text","liCount":3,
"lateText":"Late text","box":{"x":0,"y":0,"width":200,"height":100},"hiddenBox":null}`),
`playwright-stable` (`{"ok":true,"rect":{"x":0,"y":0,"width":200,"height":100,...}}`),
`playwright-click` (`{"ok":true,"count":"5"}`),
`playwright-keyboard` (`{"ok":true,"value":"!Efan"}`),
`playwright-network` (`{"ok":true}`),
`playwright-touch` (`{"ok":true,"ts":5,"te":4,"clicks":3,"last":{"x":100,"y":50,"id":0}}`).
Gate 2: all 16 old `cdp-*.mjs` scripts exit 0 with `{"ok":true}` (dom,
get-properties-enumerable, input-keyboard, input-mouse, layout-metrics,
matches-closest, network, node-dispatch, node-global, node-isconnected,
objectid-fresh, raf-rect, return-by-value, screenshot-clip, timer-tick,
touch). No old gate script was modified.

## §6. Battery + measured costs

All suites run SEQUENTIALLY (the machine flakes under load). Baselines
post-M40: default 789, real-text 809, no-default 789, paint 40, bidi 28,
devtools 95, stub 9. M41 adds 21 tests (multitab 12, two_runtimes 3,
devtools integration 6), so the hold-lines are 810 / 830 / 810 / 40 / 28 /
101 / 9.

| Suite | Result | Exit | Log |
|---|---|---|---|
| default (`cargo test --offline`) | **810 passed, 0 failed** | 0 | `~/workspace/m41-logs/battery-default.txt` |
| real-text (`cargo test --offline --features real-text`) | **830 passed, 0 failed** | 0 | `~/workspace/m41-logs/battery-realtext.txt` |
| no-default (`cargo test --offline --no-default-features`) | **810 passed, 0 failed** | 0 | `~/workspace/m41-logs/battery-nodefault.txt` |
| paint (`-p veyra-paint`) | 35 per-crate (8+17+10); +5 engine-api paint in the workspace run = **40** | 0 | `battery-paint.txt` |
| bidi (`-p veyra-bidi`) | **28** (13+15) | 0 | `battery-bidi.txt` |
| devtools (`-p veyra-devtools`) | **101** (5 unit + 96 integration) | 0 | `battery-devtools.txt` |
| stub (`cargo test -p veyra-js --no-default-features`) | **9** (7+2) | 0 | `battery-stub.txt` |
| M11 style hash (`-p veyra-style --lib m11_style_hashes_unchanged`) | ok | 0 | — |
| M11 geometry hash (`-p veyra-layout --lib m11_geometry_hashes_unchanged`) | ok | 0 | — |
| fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`) | **2000/2000, 0 panics**, slowest 1,566 µs (#1272) | 0 | `fuzz-release.txt` |

Warnings: the final runs are clean except the pre-existing real-text
`unused_mut` in `veyra-paint` `tests/raster.rs:241` (same as M39). One
`unused_mut` of mine (`two_marker_pages` in `integration.rs`) was found in
the default log and fixed; the devtools integration suite was re-run after
the fix: **96/96, 0 warnings** (`battery-devtools-integration-rerun.txt`).

Verification note — a first default run FAILED the suite at
`multitab_close_target_stops_timer` (95 passed, 1 failed): the ping count
went 6 → 7 after the close. Diagnosis: a test race, not an engine bug — one
ping landed in the window between reading `before` and the close completing
(the two are not atomic). The test now asserts the count FREEZES after the
close (two reads 400 ms apart); it passed 3× in isolation and in every full
run since. No old test was changed in meaning; no threshold was lowered.

### Measured costs (release build, `~/workspace/m41-logs/measure-release.mjs`)

Method: the release `veyra devtools` server; each tab's runtime forced into
existence with a trivial evaluate (about:blank tabs are lazy — no entry
until first JS use). RSS is the whole server process (differential 1 vs 4
tabs); idle CPU from `/proc/<pid>/stat` utime+stime over a 10 s window
(CLK_TCK=100, so 10 ms quantization). Two runs:

| Metric | Run 1 | Run 2 |
|---|---|---|
| RSS, 1 tab → 4 tabs | 16,900 → 18,776 KiB | 17,144 → 19,020 KiB |
| **RSS per tab** | **625 KiB** | **625 KiB** |
| `Target.createTarget` latencies | 2.37 / 2.48 / 3.01 ms | 2.96 / 6.59 / 34.62 ms |
| **createTarget median** | **2.48 ms** | **6.59 ms** |
| Idle CPU, 1 tab / 4 tabs | 0.2% / 0.3% of one core | 0.2% / 0.4% |
| Per-runtime-tick (differential) | 3.33 µs | 6.67 µs |

Reading: a tab costs ~625 KiB RSS (empty document + runtime; the parent's
debug-build floor was ~530 KiB/tab — same ballpark, same method). Tab
creation is a few milliseconds (one 34.6 ms outlier in run 2). Idle CPU is
0.2–0.4% of one core with 1–4 idle tabs. The per-runtime tick figure is
single-digit microseconds but **below the measurement floor for a precise
number**: `/proc` CPU accounting quantizes to 10 ms, so over a 10 s window
the differential carries ±5 µs of quantization noise — the honest claim is
"single-digit microseconds, negligible at this scale", not a point value.

## §7. Parent verification (filled by the parent agent)

**DONE.** M41 is complete and independently verified. The M40
cross-tab finding is CLOSED: every tab now has its own JS
runtime, and the exact M40 raw-CDP probe that silently
no-op'd is now Gate 2 step 2 and passes.

### Battery (mine, sequential, logs `~/workspace/m41-logs/v-*.txt`)

| Suite | Result | Exit |
|---|---|---|
| default | **810 passed** | 0, 0 warnings |
| real-text | **830 passed** | 0 (2 warning lines = pre-existing `raster.rs:241` `unused_mut` + summary) |
| no-default | **810 passed** | 0 |
| paint (`-p veyra-paint`) | 35 per-crate (+5 engine-api in workspace = 40) | 0 |
| bidi | 28 | 0 |
| devtools | **101** (5 unit + 96 integration) | 0, 0 warnings |
| stub (`-p veyra-js --no-default-features`) | 9 | 0 |
| multitab (run separately) | 12/12 | 0 |
| two_runtimes (run separately) | 3/3 | 0 |
| M11 style hash | ok | 0 |
| M11 geometry hash | ok | 0 |
| fuzz release (2000, seed 42) | **2000/2000, 0 panics**, slowest 986 µs (#1710, mine) | 0 |

Baselines post-M40 held + 21 new tests (789→810, 809→830,
789→810, devtools 95→101). Zero flakes in any of my runs
(the agent's one first-run failure was a test race in
`multitab_close_target_stops_timer`, fixed by asserting
the count freezes — I read the fixed test; it is a
discriminating assertion, not a weakened one).

### Gate 1 (mine)

`playwright-multitab.mjs`, exit 0:
`{"ok":true,"markerA":"tab-A","markerB":"tab-B","clicksA":1,"clicksB":1,"n1":9,"n2":15}`.
n1/n2 are timer counts and vary run to run (agent: 8/14);
the assertions are inequalities, so this is expected, not
a discrepancy.

### Gate 2 (mine)

`cdp-multitab.mjs`, exit 0, `{"ok":true}` — all six steps
including evaluate isolation after re-navigate,
dispatchTouchEvent isolation `1=(1,1,1) 2=(0,0,0)`,
background timer, getResponseBody per-target, closeTarget
drops the tab.

### Regressions (mine, sequential)

All 6 Gate 1 byte-identical to M40 (dom-mo full JSON,
stable, click `"5"`, keyboard `"!Efan"`, network,
touch `ts:5/te:4/clicks:3`). All 16 Gate 2 exit 0
`{"ok":true}`. No old gate script was modified — I
verified by running them, and the agent's claim holds.

### My own probe (temp script, deleted after)

A different shape from both gates: two pages (default +
hasTouch), marker leak re-check, focus per tab, and
MutationObserver delivery per tab. Result:
`{"mA":"tab-A","mB":"tab-B","focusA":"in","focusB":"in","obsA":1,"obsB":1,"ok":true}`.
The observer angle is new: each tab's own timer appends a
node and each tab's own observer fires exactly once while
the other tab is active — observer delivery is per-runtime,
as the design requires. No stray servers after any run.

### Code reads (mine)

- `TabJs` struct (lib.rs:118) + `tab_js`/`tab_js_for`/
  `tab_js_ref`/`drop_tab_js`/`close_tab` (470–530):
  as described; the nonexistent-id empty entry is
  unreachable from the actor (it switches first and errors
  on unknown targets), so the fallback is harmless.
- `setup_js_for` (600+): two-phase as claimed; hooks
  capture the TAB's Rcs (fetch hook → the tab's sink,
  layout/style/hit-test → the tab's maps + cloned doc
  root); viewport + the tab's `max_touch_points`
  forwarded to the new runtime.
- `tick_js` (1088): ascending tab-id order, ticks every
  live runtime, then `after_js_for` per tab, never
  switches the active tab. `after_js_for` (895): no
  entry creation; drains the tab's sink into the tab's
  log with the tab's loader id.
- `set_touch_emulation_for` (1390): stores per-tab +
  forwards to the live runtime. Actor
  `SetTouchEmulation` carries `target_id` (actor.rs:797);
  server arm resolves the session target.
- `begin_navigation` (1899): writes loader id + clears
  the log into the active tab's entry (creating an empty
  one if needed) BEFORE `setup_js_for` preserves it —
  the ordering D2 depends on is real.
- `dom.rs`: all runtime/registry accesses via `tab_js()`.
- Gate scripts (§5): read in full — both test what they
  claim; the Gate 1 background-timer step reads A's
  counter while only B is touched.

### Deviations D1–D7 (scrutinized, all accepted)

- **D1** (`Option<BoaRuntime>`): preserves the old `None`
  behaviour — correct, not a shortcut.
- **D2** (two-phase + preservation of log/loader/mtp):
  borrow-checker-forced; the preserved set is exactly
  the three fields that must survive re-navigation, and
  I verified the ordering that makes it work
  (`begin_navigation` before `setup_js_for`).
- **D3** (`Engine::close_tab`): a REAL gap the agent
  found — `browser_mut().close_tab` alone leaked the
  runtime and its interval kept firing. Now the single
  entry point; the actor arm uses it. Good catch.
- **D4** (`set_max_script_bytes` to all live runtimes):
  same class as `apply_viewport` — correct.
- **D5** (numeric object-id collision across tabs):
  resolution is per-tab; the test proves resolution
  isolation, not numeric inequality — the honest form.
- **D6** (registry clears removed): behaviour-preserving,
  fresh registry comes from the entry replacement.
- **D7** (compile-only adjustments): no behaviour change.

The agent's §9.1 diagnosis (missing `addEventListener`
line in the `HTML_B` fixture) is plausible and the fixed
fixture now passes — I did not re-derive the hunt, but
the test suite passing 12/12 with the listener present
is the evidence that matters.

### Measured costs (mine, release, `measure-release.mjs`)

One independent run: **RSS 647 KiB/tab** (agent: 625 KiB
both runs — same ballpark), createTarget median
**2.69 ms** (agent: 2.48 / 6.59 ms), idle CPU
**0.3% / 0.3%** of one core (1 tab / 4 tabs; agent:
0.2% / 0.3–0.4%). The tick-per-runtime figures in my
run (30 µs / 7.5 µs / diff 0) are quantization noise,
confirming the agent's honest statement that the
per-runtime tick is below the `/proc` measurement floor —
single-digit microseconds, negligible at this scale.
Parent's debug-build floor from the M41 audit was
~530 KiB/tab; release is in the same order.

### DONE decision

M41 is DONE: its named capability (per-tab JS runtimes)
is fully proven through the real driver (Gate 1), raw
CDP (Gate 2), and my own probe (markers, focus,
MutationObserver). The M40 finding is closed. Remaining
honest gaps, unchanged from the plan: no cookie/storage
isolation (that is `createUserContext`), no background
timer throttling, no per-tab emulation beyond
`maxTouchPoints`, `init_scripts` still global.

## §8. (Reserved — see §9.)

## §9. Findings

### §9.1 The dispatch failure that was a fixture bug, not an engine bug

During §4 work, `dispatch_isolated_between_tabs` failed: dispatching on B
left B's `__clicks` at 0 while a late-registered listener on the same button
fired fine. The diagnosis ran deep before the cause surfaced — a hunt that
dispatched a click on EVERY element of B's document found no listener; the
`addEventListener` binding, `wrap_node`'s pointer-keyed wrapper cache,
`run_scripts`, `BoaRuntime::eval`, and `run_phase` were all read and ruled
out; a control probe (dispatch on B first, without touching A) still failed;
and a standalone probe file with its own HTML_B PASSED while the multitab
test FAILED. The difference was one line: **`HTML_B` in `multitab.rs` never
registered the click listener at all** — `HTML_A` had the
`addEventListener('click', …)` line, `HTML_B` did not. The engine was correct
the whole time; the test fixture was missing the listener it asserted on.
Fixed by adding the line to `HTML_B`. Lesson recorded: when a load-time
listener "doesn't fire", check the fixture text before the binding.

The same diagnosis round found the three other first-run failures, all test
bugs except one real design gap (D3):
- `timer_fires_on_background_tab` read `window.__fired` on the wrong tab
  (`new_tab` makes B active; the assert ran before switching back to A).
- `close_tab_drops_runtime` closed the ONLY tab — the last-tab guard refused.
- `timer_does_not_fire_after_close` was the real gap: closing through
  `browser_mut().close_tab` bypassed the actor's `drop_tab_js`, so the closed
  tab's interval kept firing — fixed by `Engine::close_tab` (D3).

### §9.2 No further global JS state found

The plan §8 rule was checked while implementing: every per-document field
the audit named is now in `TabJs`. The one state found still global that the
plan did not name is `set_max_script_bytes` (D4 — forwarded to all live
runtimes, same class as `apply_viewport`). `init_scripts` stays global per
plan §8 (documented M21 deviation). No other global JS state was found.

### §9.3 What M41 does NOT change

- No cookie/storage isolation — that stays the `browser.createUserContext`
  milestone (M40's D1 deviation stands).
- No background-tab timer throttling — Chrome throttles background timers to
  1/s; Veyra ticks every live runtime at the 10 ms cadence (recorded
  deviation, not built).
- No per-tab emulation beyond `maxTouchPoints` (viewport / color scheme /
  reduced motion stay global).
- BiDi `addPreloadScript` stays global (plan §9 risk).
- Object ids may numerically coincide across tabs (D5); resolution is
  per-tab.
- The M40 cross-tab finding is CLOSED by this milestone: the exact M40
  raw-CDP probe (dispatchTouchEvent to target 1 after target 2 navigated)
  is now Gate 2 step 2 and passes.
