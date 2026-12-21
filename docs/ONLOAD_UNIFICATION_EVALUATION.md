# M119 Evaluation — `window.onload` / `body.onload` unification

## §0. Summary

**Verdict: DONE — one shared `load` slot, `this` = Window, sandbox load delivered.**

The M110 §3.4 named deviation is closed. `window.onload` and
the body's `onload` (attribute or IDL) are now ONE slot — the
window slot — in both directions, with last-writer-wins in
both orders, and the handler runs with `this` = the Window
(the M110 bridge ran a second copy with `this` = the body
wrapper, which the live spec contradicts). The mechanism
generalized trivially beyond `load`: all 24 window-reflecting
names in WHATWG HTML §8.1.8.1 ride the same name-based
redirect, so a body's `onhashchange` / `onmessage` / `onerror`
attribute is now the window's handler too. Sandbox realms get
their engine-driven `load`: after the main load dispatch, the
engine delivers `load` into each live sandbox runtime (its own
`window.onload` + `addEventListener("load")` fire exactly
once, against the sandbox global); a sandbox `onload` set
after the load never retro-fires. The M110 contract holds:
a body's `addEventListener("load")` still does not fire on
window load.

**Shipped:** 2 engine files + 2 JS files changed
(`runtime.rs`, `events.rs`, `bindings.rs`, `lib.rs`), 1 new
BiDi gate (9/9), 4 new + 2 corrected engine tests in
`domcontentloaded_load.rs` (14/14), 1 new veyra-js unit test
(1/1). Zero engine behavior change outside the `on*` slot
unification and the sandbox load delivery.

## §1. What the plan asked for

- Unify the slots: the body's `onload` IDL getter/setter and
  content attribute target the window slot
  (`window_listeners["load"]`); the body's `node_on_handlers`
  must no longer hold a separate `"load"` entry; deleting the
  body's inline `onload` attribute clears the window slot.
- Remove the body bridge from `dispatch_load`; verify from
  the live spec what `this` the shared handler runs with —
  do NOT guess.
- Sandbox load delivery after the main load dispatch; a
  sandbox `window.onload` set after load must not retro-fire.
- Record the full body↔window spec table; unify more than
  `load` only if the mechanism generalizes trivially,
  otherwise name the rest in §6.
- Gates: BiDi gate (double-fire both orders, read-back both
  directions, null-clears-both, sandbox load fires once,
  control silent) as a permanent regression (133 → 134);
  engine tests; M110 gate 7/7 both drivers stays green.

## §2. The probes

All probes ran BEFORE the fix, against the M118 binary
(builds exit 0, 3 pre-existing warnings). Logs:
`~/workspace/m119-logs/probe-engine-pre.log`,
`~/workspace/m119-logs/probe-gate-pre.log`.

### §2.1 Spec verification (live WHATWG HTML Standard)

The parent had already verified the table from the live
standard (plan §1, crawled 2026-11-22 02:03 UTC); the
builder re-verified the two load-bearing claims against the
same source before building:

- **The shared slot.** §8.1.8.1: the body / frameset
  element exposes event handlers that "act upon the
  element's Window" — the getter/setter/sync algorithms
  all operate via "determining the target", and "no entries
  are created in an object's event handler map for handlers
  merely exposed on it with another target" (L5659–5661).
  The body element holds NO `"load"` entry of its own.
- **`this` = Window.** The processing algorithm (L5913–
  L5914): the callback's `this` is the event's
  `currentTarget` (= the Window for `load`). The spec's own
  example (L5973–L5981): `<body onload="alert(this)">`
  shows "[object Window]", while `onclick` on the same
  element shows "[object HTMLBodyElement]". The M110 bridge
  (`this` = body wrapper) was wrong on the spec's own
  example; the window walk already passes the Window as
  `this`, so unification corrects it with no extra code.
- **Scope.** For a Window-targeted handler the element is
  null, so the scope is the realm global environment ONLY
  — no document / element / form layers (L6053–L6054,
  L6137–L6145). The M109 scope chain is element handlers
  only; window-targeted inline handlers compile with no
  scope stashes at all.
- **The full table (24 names).** Window-reflecting body
  element event handler set: `onblur onerror onfocus onload
  onresize onscroll`. WindowEventHandlers-only set (also
  reflected by `<body>`): `onafterprint onbeforeprint
  onbeforeunload onhashchange onlanguagechange onmessage
  onmessageerror onoffline ononline onpageswap onpagehide
  onpagereveal onpageshow onpopstate onrejectionhandled
  onstorage onunhandledrejection onunload`. The mechanism
  is name-based, so all 24 ride one redirect (see §3).

### §2.2 Engine probe — `domcontentloaded_load.rs`, 9 passed / 5 failed pre-fix

Four new M119 tests + the two corrected M110 `this` tests
failed; the other 8 M110 tests passed:

- `window_onload_wins_over_body_onload_attribute` —
  `window.__body === 0` failed: the body attribute fired
  (double-fire, order A).
- `body_onload_idl_wins_over_window_onload` —
  `window.__win === 0` failed: `window.onload` fired too
  (double-fire, order B).
- `body_and_window_onload_read_back_each_other` —
  `window.onload === window.__f` failed: no shared slot.
- `body_onload_attribute_fires_with_window_as_this` —
  `__bodyThisIsWindow` failed: the bridge ran the handler
  with `this` = the body.
- `body_onload_idl_fires_with_window_as_this` —
  `__bodyIdlThis` failed: same, IDL form.
- `deleting_body_onload_attribute_clears_window_slot`
  PASSED pre-fix — vacuously: the attribute handler lived
  in the node slot, never in the window slot, so
  `window.onload === null` after `removeAttribute` was true
  for the wrong reason. Post-fix it passes for the right
  reason (the dispatch sync removes the live window entry
  when the attribute disappears). Recorded honestly; the
  test is a regression test for the sync path, not a probe
  of the old behavior.

Two of the first-run failures were a TEST bug, not engine
behavior: three tests read numeric counters with `eval_str`
(which expects a `JsValue::String` and panicked at
`domcontentloaded_load.rs:31`). Fixed to `eval_bool(... ===
N)` and re-ran: the clean pre-fix probe is 9 passed /
5 failed as above.

### §2.3 BiDi gate probe — `puppeteer-onload-unification-bidi.mjs`, 2/9 pre-fix

- `double-fire-A` FAIL `win=1 body=1` — the bug, both fired.
- `double-fire-B` FAIL `body=1 win=1` — the bug, other order.
- `this-window-idl` FAIL `bodyThis=false` — `this` = body.
- `readback` FAIL — `bodyToWindow=false`,
  `windowToBody=false`, `nullViaWindow=false` (no shared
  slot; `bodyReadback` / `nullViaBody` passed vacuously —
  the body read returned its own node entry, and the window
  slot was never written).
- `this-window-attr` FAIL `attr=1 attrThis=false` — the
  attribute fired, with `this` = body.
- `sandbox-load` FAIL `listener=0 onload=0` — the unprobed
  M119 premise, confirmed: a sandbox realm's window `load`
  listeners NEVER fired (the sandboxed preload registered
  both entries; the engine never delivered `load` there).
- `sandbox-no-retrofire` FAIL `onloadAfter=0` — vacuous
  (expected 1; nothing had fired).
- `control-addEventListener-silent` PASS `listener=0` and
  `this-window-win` PASS `winThis=true` — the two controls
  were already correct.

### §2.4 What the probes do NOT cover

- `frameset` elements: the redirect covers the `frameset`
  tag (same spec rule), but Veyra has no frameset support
  and no gate exercises it — the code path is the tag check
  in `is_window_reflecting_target`, shared with `body`.
- The other 23 names beyond `load` are covered by the same
  mechanism but have no per-name gate: only `load` (and,
  incidentally, `hashchange` via the dispatch sync) is
  exercised end-to-end. A body `onhashchange` attribute
  firing on a window `hashchange` was verified by code read
  (the sync runs for every window dispatch type), not by a
  gate run — named in §6.
- Cross-realm order of the sandbox delivery: the engine
  iterates `sandbox_runtimes` in `HashMap` order. The
  realms are independent, so no cross-realm order is
  observable from a page; the gate asserts per-realm
  exactly-once only.

## §3. What was built

### §3.1 One shared slot — the redirect (all 24 names)

`crates/veyra-js/src/events.rs` — `WINDOW_REFLECTING`
(24 bare type names) + `is_window_reflecting_target(node,
event_type)` (tag `body` / `frameset` + name in the table)
+ `body_element(state)` (first `<body>`, else first
`<frameset>`, else `None`).

The redirect lives in the three choke points that already
decided node-vs-window, so no call site forks:

- `sync_inline_handler`: body/frameset + reflecting name →
  `sync_window_inline_handler` (same algorithm, window
  maps: compare attribute vs
  `window_inline_handlers[event].last_attribute`; changed
  → `remove_live_window_on_handler`, compile with
  `window_targeted=true`, push into `window_listeners`,
  record `InlineHandlerState`). Every other node/type keeps
  the M106 node path unchanged.
- `note_inline_attribute`: same redirect →
  `note_window_inline_attribute` (records the body's current
  attribute as the window baseline, no compile).
- `install_event_handler_accessor` (`bindings.rs`): the
  element getter/setter branch on
  `is_window_reflecting_target` — the getter syncs (which
  redirects) and reads `window_on_handlers` then
  `window_inline_handlers`; the setter baselines the
  attribute, removes the live window entry, and registers
  the function in `window_listeners` + `window_on_handlers`.

**The most-recent-writer rule and why no run-phase sync is
needed.** There is no parse-time or `run_scripts`-time sync
of inline handlers (the M106 sync runs at dispatch and at
compile-on-read). The ordering is preserved by the baseline:
every IDL setter — window AND body — records the body's
current attribute as `last_attribute` BEFORE installing its
handler, so a later dispatch sync sees the attribute as
unchanged and never clobbers the IDL writer. Only an actual
attribute CHANGE (via `setAttribute` / `removeAttribute`)
makes the sync recompile and win. That is the same mechanism
the node path has used since M101/M106, applied to the
window slot.

**`this` and scope.** The shared handler runs through the
window walk, whose `this` is the Window — the spec's
example, with no extra code. The compile is window-targeted
(`compile_inline_handler(..., window_targeted: bool)`):
no scope stashes, source `(function(event){\n<body>\n})`
— the scope is the realm global env only, per spec step 9.
The node path passes `false` and is byte-identical to
before.

### §3.2 The window sync — two sites

- `sync_body_window_handler(ctx, state, event_type)`:
  find the body element, call
  `sync_inline_handler_for_dispatch` (document-realm only;
  a sandbox walk never compiles the body's attribute).
- `dispatch_event_at_window` calls it at the top, before the
  snapshot — for EVERY window dispatch type (`load`,
  `hashchange`, `popstate`, `message`, `window.dispatchEvent`,
  and the M113 drain replay). This covers scriptless pages
  and attribute changes after `run_scripts`.
- The window `on*` getter calls it too (compile-on-read
  parity with the M101 node getter): `window.onload` now
  returns the compiled attribute handler when only the
  attribute is set — it returned `null` before M119.

### §3.3 The bridge is deleted; `load` is one dispatch

`BoaRuntime::dispatch_load` (`runtime.rs`): the §2.3 bridge
block is deleted in full; the function is now the window
dispatch + `drain_staging()`. Its doc comment is rewritten
— the §3.4 deviation is closed, and the `this` correction
is recorded (the old bridge passed `this` = the body
wrapper, contradicting the spec example). The M110 contract
is preserved by construction: the window walk reads only
`window_listeners`, so a body's `addEventListener("load")`
(node listeners) never runs on window load.

`dispatch_event_at_window_for_drain`'s doc comment is
updated (it said "NO body-onload bridge — that belongs to
`dispatch_load` only"; the bridge no longer exists — the
body's attribute is already in the window slot, so a
replayed dispatch runs it exactly as a main dispatch would).

### §3.4 Sandbox load delivery — direct, not a drain

`Engine::dispatch_js_load` (`lib.rs:3864`): after the main
`rt.dispatch_load()`, it iterates `tab.sandbox_runtimes`
and calls the new `BoaRuntime::dispatch_load_in_sandbox()`
on each. That method builds a fresh `load` `EventState` and
calls the new
`events::dispatch_event_at_window_local` — the window walk
WITHOUT `queue_inline_dispatch` and WITHOUT any
body-attribute sync.

**Deviation from the plan's literal §3 wording (recorded,
parent to adjudicate in §7).** The plan says to "queue the
deferred window-load dispatch for each live sandbox runtime
(drain after the main dispatch returns, same shape as the
M112/M113 drain)". That direction is backwards for this
case: the drain replays a SANDBOX dispatch IN MAIN. Here
the dispatch originates in the engine and must be delivered
INTO each sandbox realm — there is nothing to queue and no
main replay to run. Direct delivery is the M112/M113 shape
with the direction reversed: one engine-driven dispatch per
live sandbox runtime, after the main dispatch, each walking
that runtime's own `window_listeners` against its own
global. A queue-then-drain implementation would have
delivered `load` into main a second time (double-fire) or
nowhere. The no-retro-fire property follows: nothing
re-runs on a later evaluate — the delivery happens once,
at load time, in the engine.

### §3.5 State and accessors

- `HostState::window_inline_handlers: HashMap<String,
  InlineHandlerState>` (`runtime.rs`) + init in
  `HostState::new` — the window slot's inline state,
  mirroring `node_inline_handlers`.
- `remove_live_window_on_handler` (`bindings.rs`): window
  mirror of `remove_live_on_handler` — removes the IDL
  entry (`window_on_handlers`) and the inline entry
  (`window_inline_handlers`, `ref_id` taken), deletes the
  `__cb_` ref, retains out of `window_listeners`;
  `last_attribute` is KEPT (same rule as the node variant).
  The window IDL setter now calls it instead of its inline
  removal code (behavior-identical for IDL-only pages).
- `is_live_on_handler` also checks the window maps, so
  `removeEventListener` cannot strip a window-slot `on*`
  entry (a body's `onload` compiled into
  `window_listeners` is still an `on*` entry).
- No-js stubs: `dispatch_load_in_sandbox` returns `false`,
  mirroring `dispatch_load`.

### §3.6 What was NOT touched

`run_scripts` order (M115), the owner-tag (M117), the
sandbox lifecycle (M111) — untouched. No changes to the
DCL dispatch, `readystatechange`, the observer log, or the
BiDi/CDP servers.

## §4. Gates

### §4.1 BiDi gate — `puppeteer-onload-unification-bidi.mjs`, 9/9 exit 0

Log: `~/workspace/m119-logs/gate1-bidi.log`. Puppeteer +
raw-WS sandbox part, local HTTP fixtures, debug server.
All 9 assertions (8 named in the plan + the `this` split
into attr/IDL/window lines):

| assertion | result |
|---|---|
| `double-fire-A` (head `window.onload` later) | PASS `win=1 body=0` |
| `double-fire-B` (body IDL later) | PASS `body=1 win=0` |
| `readback` (both directions + null both ways) | PASS all five `true` |
| `this-window-attr` (attribute alone) | PASS `attr=1 attrThis=true` |
| `this-window-idl` (body IDL) | PASS `bodyThis=true` |
| `this-window-win` (window IDL) | PASS `winThis=true` |
| `sandbox-load` (preload listener + onload) | PASS `listener=1 onload=1` |
| `sandbox-no-retrofire` (set after load) | PASS `onloadAfter=1` |
| `control-addEventListener-silent` | PASS `listener=0` |

The sandbox case registers a sandboxed preload script
(`script.addPreloadScript`, `sandbox: 'iso'`,
`contexts: [ctx]`) that sets `window.__sbxListener = 0`,
`window.__sbxOnload = 0`, registers a `load` listener and
`window.onload`, then navigates; counters are read from the
sandbox realm via raw-WS `script.evaluate`. The preload is
removed afterwards. Kept as a permanent regression:
`run-regressions.sh` picks it up via the `puppeteer-*.mjs`
glob (comment added, suite 133 → 134).

### §4.2 Engine tests

- `crates/veyra-engine-api/tests/domcontentloaded_load.rs`:
  **14/14** (`test-dcl2.log`). 4 new M119 tests
  (`window_onload_wins_over_body_onload_attribute`,
  `body_onload_idl_wins_over_window_onload`,
  `body_and_window_onload_read_back_each_other`,
  `deleting_body_onload_attribute_clears_window_slot`)
  + 2 corrected M110 tests (see §4.3) + 8 unchanged M110
  tests.
- `crates/veyra-js/src/runtime.rs` (unit):
  `sandbox_load_delivery_fires_sandbox_window_handlers_only`
  **1/1** (`test-sbx-unit2.log`) — sandbox `onload` +
  listener fire exactly once; main's `onload` does not fire
  from the sandbox delivery; the body's `onload` attribute
  (present in the test document) does not run in the
  sandbox.

### §4.3 Two M110 tests corrected (expectation was wrong, not the engine)

The M110 tests asserted the OLD bridge behavior, which the
live spec contradicts:

- `body_onload_attribute_fires_with_body_as_this` →
  renamed `..._with_window_as_this`, fixture probe
  `__bodyThisIsBody` → `__bodyThisIsWindow`. Given its own
  page (attribute alone): the shared FIXTURE also sets
  `window.onload` in its head script, and the head script
  is the later writer — the attribute is correctly shadowed
  there, so the test can no longer use the fixture.
- `body_onload_idl_fires_with_body_as_this` → renamed
  `..._with_window_as_this`, `__bodyIdlThis` now checks
  `(this === window)`.
- `load_html_path_fires_both_events`: `__bodyOnload` is now
  asserted FALSE, with a comment — the fixture's head
  script shadows the attribute (shared slot, last writer
  wins). The test's name ("both events") means DCL + load,
  not both onload handlers.
- The module doc comment is updated (bridge → shared slot).

This follows the M112 precedent: when a gate/test
expectation is wrong and the engine is right per the live
spec, correct the test and record it.

**The same correction applied to the two M110 gate
scripts** (found by the regression run, not by inspection:
both failed assertion 5 as-run, 132/134 —
`playwright-domcontentloaded-load.mjs` "expected true, got
undefined", `puppeteer-domcontentloaded-load-bidi.mjs`
"expected true, got null"). Their fixtures carry the same
conflict as the engine FIXTURE: a head script setting
`window.onload` PLUS a body `onload` attribute. Assertion 5
("body onload fires") is now "body onload shadowed by
`window.onload`" — `__bodyOnload == null` (the `== null`
covers both serializations of "never set": BiDi returns
null, CDP drops the key → undefined). The body-attribute-
fires coverage lives in the M119 gate (`this-window-attr`)
and the engine tests. Both corrected gates re-run **7/7**
(`m110-bidi-rerun.log`, `m110-cdp-rerun.log`).

## §5. Verification tallies (builder runs; parent verifies independently)

- Builds debug + release: exit 0; warnings = the same 3
  pre-existing (`bindings.rs:884/905`, `observer.rs:215`).
  (`build-debug2.log`, `build-release2.log` — the first
  debug/release builds, `build-debug.log` /
  `build-release.log`, were the pre-fix baseline; the
  `-2` builds are post-fix.)
- Gate 1 BiDi: **9/9 exit 0** (§4.1).
- Engine: `domcontentloaded_load` **14/14**;
  `sandbox_load_delivery` **1/1**.
- Battery (`battery-progress.txt`, 02:20–02:56 WIB):
  default **1551/0**, realtext **1571/0**, nodefault
  **1550/1 as-run → 1551/0 effective**, stub **52/0**,
  TND **73/47**, fuzz **2000/2000** (slowest 15,758 µs
  #0), M11 ✓✓ (both hash tests ok). Cross-check
  **4797/47 as-run → 4798/47 effective**. Deltas vs M118
  are exactly +5/+5/+5 (4 new engine-api tests + 1 new
  veyra-js unit test), zero other movement. The one
  as-run failure is the standing flake
  `unresolvable_host_is_a_dns_error` (30 s DNS timeout
  under load, `veyra-net/tests/client.rs:199`); isolated
  re-run passes in 0.18 s (`flake-dns-rerun.log`).
- Regressions: **132/134 as-run → 134/134 effective**.
  The 2 as-run failures are the two M110 gates
  (`playwright-domcontentloaded-load.mjs`,
  `puppeteer-domcontentloaded-load-bidi.mjs`), both on
  assertion 5 — the bridge-era expectation that the body
  attribute fires alongside `window.onload` (see §4.3:
  the fixture's head script is the later writer, so the
  attribute is correctly shadowed). Both gates were
  corrected the same way as the engine tests and re-run
  individually: **7/7 each driver** (`m110-bidi-rerun.log`,
  `m110-cdp-rerun.log`). No other regression moved; the
  new M119 gate passes in the glob run
  (`reg-bidi-puppeteer-onload-unification-bidi.mjs.log`).
- Raw: **12/12** (`raw-out.log`).
- Gate 3: **23/23** (`gate3-out.log`).
- Probes 11/11 both drivers: covered by the regression
  glob (the two M71 probe scripts run inside it — see the
  `reg-*-modern-probe-*.log` and
  `reg-playwright-probe.mjs.log` files; both passed).
- Old probe **3/3 as-run** (`old-probe.log`, exit 0, all
  `firstFailure: null`): example goto 951 ms, hackernews
  1,346 ms, wikipedia 8,843 ms, innerText 109,512,
  textContent 146,731 — the baselines, unchanged.
- M110 gate re-run (7/7 both drivers): **7/7 + 7/7**
  (see regressions bullet — corrected gates, re-run
  individually after the fix).

## §6. Follow-ups (named, not authorized — the rest of the chain)

- Per-name gates for the other 23 window-reflecting names
  (only `load` is exercised end-to-end; a body
  `onhashchange` attribute firing on window `hashchange`
  is verified by code read only — §2.4).
- `frameset.onload`: same rule, no frameset support today,
  no gate.
- Worker realms, sync delivery, combined CDP+BiDi server
  (the rest of the chain).

## §7. [PARENT — verified 2026-11-22 ~10:41 WIB]

**Verdict: DONE, verified independently. The M110 §3.4
deviation is closed; the sandbox load silence is closed
too.**

### §7.1 Spec — parent re-verified from the live standard

The builder's three load-bearing spec claims were checked
by the parent against the WHATWG HTML Standard live page
(crawled 2026-11-22 03:14 UTC, page id
3620268239249433554, §8.1.8.1):

- **Shared slot:** L5636–5639 ("the `body` and `frameset`
  elements expose several event handlers that act upon the
  element's `Window` object"), L5659–5661 ("Entries are
  not created in the event handler map of an object for
  event handlers that are merely exposed on that object,
  but have some other object as their targets"), and the
  getter/setter algorithms (L5673, L5681) determine the
  target FIRST. The body holds no `"load"` entry of its
  own — the shared-slot model is exactly right.
- **`this` = Window:** the spec's own example, L5973–
  L5981: `<body onload="alert(this)">` → `"[object
  Window]"`, while `onclick` on the same element →
  `"[object HTMLBodyElement]"`. The processing algorithm
  (L5913–5914) sets callback `this` to the event's
  `currentTarget`. The M110 bridge (`this` = body wrapper)
  contradicted the spec's own example; the correction is
  right, not a judgment call.
- **Scope global-only:** L6053–6054 (for a Window target
  the element is null) and L6137–6145 (document/form/
  element scope layers apply only when the element is
  non-null). Window-targeted inline handlers compile with
  no scope stashes — correct.

### §7.2 The §3.4 deviation — ACCEPTED

The plan's §3 said to "queue the deferred window-load
dispatch for each live sandbox runtime (drain after the
main dispatch returns, same shape as the M112/M113
drain)". The builder built direct per-runtime delivery
instead, and the direction argument is correct: the drain
replays a SANDBOX dispatch IN MAIN. Here the dispatch
originates in the engine and must be delivered INTO each
sandbox realm — there is nothing to queue and no main
replay to run. A queue-then-drain implementation would
have delivered `load` into main a second time
(double-fire) or nowhere. Verified from code:
`dispatch_js_load` (`lib.rs:3864`) iterates
`sandbox_runtimes` calling `dispatch_load_in_sandbox`
(`runtime.rs:3446`), which walks the window via
`dispatch_event_at_window_local` (`events.rs:340`) — no
`queue_inline_dispatch`, no body-attribute sync (the
body's attribute belongs to the document realm; it lives
in main's window slot). The no-retro-fire property follows
from the delivery happening once, at load time, in the
engine — the parent's own gate run confirms
`sandbox-no-retrofire` PASS (`onloadAfter=1`).

### §7.3 The M110 test/gate corrections — ACCEPTED (M112 precedent)

Two M110 engine tests and both M110 gate scripts were
corrected because their expectations asserted the old
bridge behavior. The parent agrees: the expectation was
wrong, the engine is right per the live spec (§7.1). The
fixture conflict is real and was verified by the parent
from the gate logs: the fixture sets `window.onload` in
its head script AND carries a body `onload` attribute —
last writer wins, so the attribute is correctly shadowed
(gate assertion 5 now reads "body onload shadowed by
`window.onload`"). The body-attribute-fires coverage is
not lost: it lives in the M119 gate (`this-window-attr`)
and the engine tests. The corrected gates re-run **7/7**
on the parent's own runs, both drivers, with assertion 5
reading as the shadowed case.

### §7.4 Parent tallies — identical to the builder's effective numbers

- Builds debug + release: exit 0; warnings = the same 3
  pre-existing (`bindings.rs:884/905`, `observer.rs:215`).
- Gate `puppeteer-onload-unification-bidi.mjs`: **9/9
  exit 0** on the parent's own run (double-fire-A win=1
  body=0, double-fire-B body=1 win=0, readback all five
  true, this-window attr/idl/win all true, sandbox-load
  listener=1 onload=1, sandbox-no-retrofire
  onloadAfter=1, control silent listener=0).
- Engine tests `domcontentloaded_load`: **14/14**;
  `sandbox_load_delivery`: **1/1** (parent runs).
- M110 gates (corrected): **7/7** BiDi + **7/7** CDP on
  the parent's own runs (both print `ALL OK`).
- Battery: default **1551/0**, realtext **1571/0**,
  nodefault **1551/0**, stub **52/0**, TND **73/47**, fuzz
  **2000/2000** (slowest 13,796 µs #0), M11 ✓✓, cross-
  check **4798/47**. Deltas vs M118 are exactly +5/+5/+5
  (4 new engine-api tests + 1 new veyra-js unit test).
  The parent's run had NO flakes — the builder's DNS flake
  (`unresolvable_host_is_a_dns_error`) did not reproduce.
- Regressions: **134/134 as-run** (the corrected M110
  gates pass inside the glob; the new M119 gate passes
  inside it). Raw **12/12**, Gate 3 **23/23**, probes
  11/11 both drivers inside the glob, old probe **3/3
  as-run** (example 1,057 ms, hackernews 712 ms,
  wikipedia 8,627 ms, innerText 109,512, textContent
  146,729 — the 2-char textContent difference vs the
  builder's 146,731 is live-page drift, immaterial).
- Suite: regressions 133 → **134**; engine tests +5.

### §7.5 Process notes

- The parent's own driver-copy `sed` wrote
  `L=.../m119-logs-v-v` (the M118 parent drivers already
  ended in `-v`, and the pattern matched the `m118-logs`
  prefix). The bad value was visible in the `grep ^L=`
  output and was fixed BEFORE any suite ran; the diff
  check had masked it (its normalization turned
  `m119-logs-v-v` back into `m118-logs-v`). Lesson: the
  diff check is not a substitute for reading the `L=`
  lines. No evidence was lost — builds don't use `L=`
  and no suite had run yet.
- The builder's run was interrupted once by a VM restart
  (unit test + battery survived, re-run from checkpoint);
  the parent's runs were uninterrupted.
- The 24-name generalization (§3.1) is accepted as built:
  the mechanism is name-based (`WINDOW_REFLECTING`), so
  all 24 ride one redirect. Only `load` is exercised
  end-to-end; per-name gates for the other 23 stay a named
  follow-up (§6), as does the `frameset` case.
