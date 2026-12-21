# M126 — Click-to-focus — Evaluation

## §0 Summary

**Finding F2 (Testing #3, JS standard compatibility):** a mouse click never
moved focus — `document.activeElement` stayed the body and `keyboard.type`
typed nowhere until JS `element.focus()` was called first.

**Fix:** `Engine::dispatch_mouse_event` now focuses the hit target in the
`MouseEventKind::Pressed` arm, after dispatching `mousedown`, when the
mousedown dispatch returned true (default not prevented) — reusing the
existing `focus_element` (`crates/veyra-js/src/bindings.rs:794`) via a new
`BoaRuntime::focus_node` seam (`crates/veyra-js/src/runtime.rs`). Focus
happens on mousedown only; the Released arm gains no focus code and
`dispatch_click` stays unfocused.

**Spec verdicts (verified from the live standards, §2.1):**
- Focus on user activation with trigger `"click"`: HTML Standard §6.6.4.
- A canceled mousedown prevents the focus: Pointer Events, §"The
  `mousedown` event" note.
- `HTMLElement.click()` does **not** move focus — decided by the spec
  itself (HTML §6.6.4 note + §6.5 `click()` steps); `dispatch_click`
  stays unfocused and gate check 9 pins that.

**Gates:** two new driver scripts, 9 checks each —
`crates/veyra-bidi/tests/client/puppeteer-click-focus-bidi.mjs` (BiDi) and
`crates/veyra-devtools/tests/client/playwright-click-focus.mjs` (CDP).
Negative control: both **0/9** on the unmodified tree. Fixed tree: **9/9
both**.

**Engine tests:** 3 new tests in `crates/veyra-engine-api/tests/hit_test.rs`
(the trivial seam — the M37 harness already hit-tests
`dispatch_mouse_event`): press focuses the hit target, press skips
unfocusable/disabled targets, canceled mousedown blocks focus and JS
`el.click()` never focuses. `hit_test` 4 → **7 tests**.

**Deviations:** three corrections — (1) the seam must be `pub`, not
`pub(crate)` (§5.1); (2) gate check 2 must use raw `keyboard.type`, not
`page.type` (§5.2); (3) the battery caught a missing no-js `focus_node`
stub (TND failed to compile, §5.4) and the new engine tests needed
`#[cfg(feature = "js")]` gating (TND 73/50 → 73/47, §5.5). One
gate-implementation note — check 6 (disabled input) on the CDP path uses
`page.mouse.click` because Playwright's `locator.click` waits for the
element to become enabled (§5.3).

**Battery expectation (3 new engine tests × 3 phases):** default 1572,
realtext 1592, nodefault 1572, stub 52, cross-check 4861/47. Regressions
143 → **145**.

## §1 The finding

Testing #3 (JS standard compatibility, 2026-11-22) reported F2: after a
mouse click on a text input, `document.activeElement` remained the body
and a subsequent `keyboard.type` typed nowhere. Only an explicit JS
`element.focus()` call made typing land. Both drivers (Puppeteer/BiDi and
Playwright/CDP) showed the same behavior — the gap was in the engine,
not the adapters.

The cause was in `Engine::dispatch_mouse_event`
(`crates/veyra-engine-api/src/lib.rs:3974`): it hit-tested and dispatched
`mousedown` / `mouseup` / `click` / `dblclick`, but never focused the hit
target. Its own doc comment at lib.rs:3962 said so outright: "No focus
change is made (Veyra has no focus model — recorded deviation)". That
deviation was stale: a focus model exists since M66 (`focus_element`,
`is_focusable`, blur/change ordering, selection preservation) — the
mouse path simply never called it.

## §2 Design

### §2.1 Spec verification (live standards, read 2026-11-23)

**(1) Focus on mousedown; a canceled mousedown prevents focus.**

HTML Standard §6.6.4 ("Focus on user activation"):

> "When a user activates a click focusable focusable area, the user agent
> must run the focusing steps on the focusable area with *focus trigger*
> set to "`click`"."

Pointer Events, §"The `mousedown` event" note:

> "Many implementations use the `mousedown` event to begin a variety of
> contextually dependent default actions. These default actions can be
> prevented if this event is canceled."

So the focus step runs on mousedown and is gated on the mousedown not
being canceled — exactly what the fix does: capture the dispatch closure's
bool (default-not-prevented, §2.2) and focus only when it is true.

**(2) `HTMLElement.click()` does NOT move focus — decided by the spec.**

HTML Standard §6.6.4 note, verbatim:

> "Note that focusing is not an activation behavior, i.e. calling the
> `click()` method on an element or dispatching a synthetic `click` event
> on it won't cause the element to get focused."

HTML Standard §6.5 (`click()` steps): disabled → return; click-in-progress
→ return; set the click-in-progress flag; **fire a synthetic pointer
event named `click`** (not trusted); unset the flag. No focus step
anywhere. Therefore `dispatch_click` (lib.rs:3881) stays unfocused and
gate check 9 asserts no focus from `el.click()`.

### §2.2 The dispatch bool already means "default not prevented"

The dispatch closure inside `dispatch_mouse_event` returns the result of
`BoaRuntime::dispatch_mouse_event` (runtime.rs:3420), which returns the
result of `dispatch_event_at_node` — true when the event's default was
not prevented. That meaning is documented on `BoaRuntime::dispatch_event`
(runtime.rs:3360–3364: "Returns `false` when the event was cancelable
and its default was prevented"). No new plumbing was needed to learn
whether mousedown was canceled; the fix only captures the return value
that was previously discarded in the Pressed arm.

### §2.3 What the fix reuses (untouched)

`focus_element` (bindings.rs:794) — checks `is_focusable` (:751:
input/textarea/select/button unless disabled, `a[href]`, anything with
`tabindex` or `contenteditable`) + `is_connected_node`; no-ops when
already focused (`Rc::ptr_eq`); blurs the current element first
(`blur_focused`: `change` if the value moved since focus, then
`focusout`, then `blur`); preserves input selection (M66); sets
`active_element` (HostState shared, runtime.rs:1012); dispatches `focus`
(non-bubbling) + `focusin` (bubbling). None of this changed — the mouse
path now just calls it.

### §2.4 No-runtime fallback

`tab_js().runtime_mut()` returns `None` when the tab has no JS runtime
(no-`js` build). The fix then does nothing — no focus, no error, same as
before. Recorded, not special-cased.

### §2.5 What was NOT changed

- No focus in the Released arm (focus is a mousedown default action).
- No change to `focus_element`, `is_focusable`, blur/change ordering, or
  selection behavior.
- No change to `dispatch_click` (see §2.1 (2)).
- No sandbox/realm consideration: the pressed target is a main-realm
  node by construction of the hit test; `focus_node` runs in the tab's
  runtime like every other `dispatch_mouse_event` call.

## §3 Implementation

### §3.1 The seam — `BoaRuntime::focus_node` (`crates/veyra-js/src/runtime.rs`)

Added after `dispatch_click`:

```rust
/// Focus `target` through the shared `focus_element`
/// (`bindings.rs` — the `element.focus()` path, M66
/// selection preservation included). M126: the seam the
/// engine's mouse-press path uses to focus the hit target
/// after an unprevented `mousedown`. `pub` (not
/// `pub(crate)`): the engine crate calls it, and
/// `pub(crate)` does not cross crates. No-op for a
/// non-focusable / disconnected node (checked inside
/// `focus_element`); no-op when already focused.
pub fn focus_node(&mut self, node: &NodeRef) {
    crate::bindings::focus_element(&self.state, node, &mut self.context);
}
```

One line of real logic; the doc comment carries the §5.1 correction.

### §3.2 The call site — `dispatch_mouse_event` (`crates/veyra-engine-api/src/lib.rs:3974`)

Pressed arm (after the mousedown dispatch):

```rust
MouseEventKind::Pressed => {
    let not_prevented = dispatch(self, "mousedown");
    // M126: focus the hit target on mousedown (HTML §6.6.4 ...
    // a canceled mousedown prevents the focus). ...
    if not_prevented {
        if let Some(mut runtime) = self.tab_js().runtime_mut() {
            runtime.focus_node(&target);
        }
    }
}
```

### §3.3 The stale comment — lib.rs:3962

Updated from "No focus change is made (Veyra has no focus model —
recorded deviation)" to describe the new behavior: the Pressed arm
focuses the hit target after an unprevented mousedown; the Released arm
does not focus; `el.click()` never focuses.

### §3.4 Files changed

| File | Change |
|---|---|
| `crates/veyra-js/src/runtime.rs` | `focus_node` seam added (after `dispatch_click`, js impl) + no-op stub in the `#[cfg(not(feature = "js"))]` impl (:4299, §5.4) |
| `crates/veyra-engine-api/src/lib.rs` | Pressed arm focuses after unprevented mousedown (:4025–4040); doc comment updated (:3962) |
| `crates/veyra-engine-api/tests/hit_test.rs` | 3 new engine tests + `FOCUS_HTML` fixture (§4.2), all `#[cfg(feature = "js")]`-gated (§5.5) |
| `crates/veyra-bidi/tests/client/puppeteer-click-focus-bidi.mjs` | New gate, 9 checks |
| `crates/veyra-devtools/tests/client/playwright-click-focus.mjs` | New gate, 9 checks |

## §4 Gates

### §4.1 Driver gates (9 checks each, loopback fixture only)

Fixture: two text inputs (`#a`, `#b`), a button (`#btn`), a disabled
input (`#dis`), a plain div (`#plain`), an `a[href]` (`#link` — present
for completeness, not clicked). Focus-event counters installed before
any click.

1. Click `#a` → `activeElement` is `#a`; `focus`/`focusin` 1 each.
2. Raw `keyboard.type('xy')` after the click lands in `#a`
   (`value === 'xy'`, still focused). Raw keys, not `page.type` — see
   §5.2.
3. Click `#b` → `#a` `focusout`/`blur`/`change` 1 each (value moved
   since focus), `#b` `focus`/`focusin` 1 each.
4. Click `#btn` → `activeElement` is the button; `#b` blurred.
5. Click `#plain` → `activeElement` unchanged, no focus event.
6. Click `#dis` → no focus. (CDP path uses `page.mouse.click` at the
   element's centre — see §5.3.)
7. `mousedown` `preventDefault` (via `window.__block` flag) → click
   does NOT focus.
8. Unblocked re-click focuses `#a`; a second click on the already
   focused `#a` fires no second `focus`/`focusin` (`Rc::ptr_eq`
   no-op).
9. JS `document.getElementById('b').click()` → no focus,
   `activeElement` stays `#a` (HTML §6.6.4 note).

### §4.2 Engine tests (`hit_test.rs`, 4 → 7)

The M37 harness already hit-tests `dispatch_mouse_event` over the
engine's real geometry map, so the seam was trivial — no new harness.

- `dispatch_mouse_press_focuses_hit_target` — Press on `#a` → focused
  (`focus`/`focusin` 1); Press on `#b` → `#a` `focusout`/`blur` 1, `#b`
  focused; Press on `#btn` → button focused.
- `dispatch_mouse_press_skips_unfocusable` — Press on the plain div, then
  on the disabled input → `activeElement` stays `BODY`, no focus events.
- `dispatch_mouse_press_mousedown_prevented_and_js_click` — with
  `window.__block = true`, Press on `#a` → no focus; unblocked Press →
  focused; JS `el.click()` on `#b` → `activeElement` stays `#a`, no
  focus event on `#b`.

Fixture: five 200×30 blocks stacked from y=0 (`#a` 0–30, `#b` 30–60,
`#btn` 60–90, `#dis` 90–120, `#plain` 120–150), `body { margin: 0 }`.

## §5 Deviations and corrections

### §5.1 Plan correction — the seam MUST be `pub`, not `pub(crate)`

The plan said `pub(crate)` is reachable "same crate". Wrong:
`BoaRuntime` lives in `veyra-js`; the caller lives in `veyra-engine-api`
— a different crate. The first build failed with E0624 ("method
`focus_node` is private"). The seam was changed to `pub` with an
explanatory comment, matching the existing cross-crate methods on
`BoaRuntime` (`dispatch_mouse_event`, `dispatch_click`). No other code
change.

### §5.2 Gate correction — check 2 must use raw `keyboard.type`

The first gate draft used `page.type('#a', 'xy')`. The negative control
caught it: on the unmodified tree that check PASSED — both Puppeteer's
and Playwright's `page.type` focus the element themselves before typing,
so the typed text landed even though the click never focused. Check 2 now
uses raw `keyboard.type('xy')` (no implicit focus), which is also the
user-visible proof from Testing #3. After the fix, the negative control
is a clean **0/9 on both drivers**.

### §5.3 Gate-implementation note — CDP check 6 uses `page.mouse.click`

Playwright's `locator.click` / `page.click` waits for the element to
become actionable; on a disabled input it times out after 30 s (observed
in the first CDP gate run: checks 1–5 passed, then `page.click: Timeout
30000ms exceeded` on `#dis`). The CDP check 6 therefore uses
`page.mouse.click` at the element's centre — the direct Input path with
no actionability waiting, the same pattern `playwright-click.mjs` group 2
uses. Puppeteer's `page.click` has no such wait, so the BiDi script keeps
`page.click('#dis')`. (Note: `page.context().newCDPSession(page)` was
considered and rejected — it needs `Target.attachToBrowserTarget`, which
Veyra does not implement; see `cdp-scroll.mjs` header.)

### §5.4 Battery-caught defect — the no-js `focus_node` stub was missing

The first battery's true-nodefault phase failed to compile: `focus_node`
existed only in the `#[cfg(feature = "js")]` impl of `BoaRuntime`, but
the engine calls it unconditionally, and the `#[cfg(not(feature =
"js"))]` impl had no such method (E0599 at lib.rs:4035). Fixed with a
no-op stub in the no-js impl (runtime.rs:4299), following the existing
pattern (`dispatch_click`, `dispatch_mouse_event`,
`dispatch_touch_event` all have stubs there). A no-op is correct: focus
state is observable only through JS, which cannot run in that build.
TND re-run after the fix: 73/47.

### §5.5 Test-gating correction — the new engine tests are js-dependent

After the §5.4 fix, TND tallied 73/50: the 3 new `hit_test` tests failed
in the no-js build because they read state through `evaluate_js`. The
3 tests + their exclusive helpers are now `#[cfg(feature = "js")]`-gated
(the `#[test]`-then-`#[cfg]` placement matches `js.rs`). The 2
pre-existing M37 js-dependent tests in the same file stay ungated —
they are part of the standing 47 TND failures and not this milestone's
to change. TND re-run after gating: **73/47** (FAILED suites
byte-identical to M125).

### §5.6 What did NOT deviate

- The focus step is exactly the plan's: Pressed arm, after mousedown,
  gated on the dispatch bool, via `focus_element`. No change to
  `focus_element` / `is_focusable` / blur / change / selection.
- No engine-test harness was invented — the M37 `hit_test.rs` seam was
  used as the plan allowed ("decide; if none, driver gates are the
  proof"). Three engine tests exist, so both layers prove the fix.

## §6 Builder verification

### §6.1 Builds

- Debug build: exit 0, exactly the 3 pre-existing warnings
  (`bindings.rs:893/914`, `observer.rs:215` — `grep -c "^warning"` = 4
  including the summary line). Log `build-debug.log`.
- Release build: exit 0, same 3 warnings. Log `build-release.log`.

### §6.2 Gates (own runs, fixed tree)

- BiDi `puppeteer-click-focus-bidi.mjs`: **9/9, exit 0**.
  Log `gate-bidi-fixed.log` (re-run after restore:
  `gate-bidi-restore.log`, also 9/9).
- CDP `playwright-click-focus.mjs`: **9/9, exit 0**.
  Log `gate-cdp-fixed.log` (re-run after restore:
  `gate-cdp-restore.log`, also 9/9).
- First CDP run failed at check 6 with the 30 s `page.click` timeout on
  the disabled input (§5.3) — fixed by switching to `page.mouse.click`.

### §6.3 Negative control (unmodified tree: Pressed arm reverted to bare `dispatch(self, "mousedown")`, `focus_node` left in place, unused)

- Round 1 (with the `page.type` check 2): both exit 1, **1/9** — check 2
  passed on the unmodified tree, which exposed the §5.2 flaw.
- Round 2 (with raw `keyboard.type` check 2): both exit 1, **0/9** —
  every check fails. Logs `gate-bidi-negative.log`,
  `gate-cdp-negative.log`.
- Restore verified byte-identical (`cmp` against
  `lib.rs.fixed`), then debug + release rebuilt (exit 0) and both gates
  re-run 9/9.

### §6.4 Engine tests

- `cargo test -p veyra-engine-api --test hit_test`: **7/7**
  (4 pre-existing + 3 new). Log `unit-hit-test.log`.

### §6.5 Battery

Run 2026-11-23 19:25:17–19:58:05 UTC, exit 0 overall. Logs
`battery-{default,realtext,nodefault,stub,true-nodefault}.log`,
`fuzz.log`, `battery-m11-{style,geometry}.log`.

- Default: **1572 passed / 0 failed** (M125 1569 + 3 new engine tests).
- Realtext: **1592 passed / 0 failed** (M125 1589 + 3).
- Nodefault: **1572 passed / 0 failed** (M125 1569 + 3).
- Stub (`-p veyra-js --no-default-features`): **52/0**.
- True-nodefault (`-p veyra-engine-api --no-default-features`):
  **73 passed / 47 failed, exit 101 (expected)** — the FAILED suites
  are byte-identical to M125 (3/10, 2/2, 0/14, 0/12, 0/9).
- Fuzz: **2000/2000 iterations, 0 panics**, slowest 13,294 µs (#0).
- M11: **✓✓** (style 1/1, geometry 1/1).
- Cross-check: **4861/47** (1572+1592+1572+52+73 passed / 47 TND
  failures) — exactly the predicted +9 vs M125 (4861 = 4852 + 3×3).
- No flakes in any phase this run (all four suites clean as-run).

**TND incident (caught by this battery, fixed before the suites below
ran):** the first battery's true-nodefault phase did NOT produce the
73/47 tally — it failed to COMPILE (exit 101, 0 "test result" lines)
with `error[E0599]: no method named 'focus_node' found for struct
RefMut<'_, BoaRuntime>'` at `lib.rs:4035`. The seam had been added
only to the `#[cfg(feature = "js")]` impl; the `#[cfg(not(feature =
"js"))]` impl (which also defines `dispatch_click` /
`dispatch_mouse_event` stubs) had no `focus_node`. Fixed by adding a
no-op `focus_node` stub to the no-js impl (runtime.rs:4299) — focus
state is only observable through JS, which cannot run in that build.
See §5.4.

**Second TND incident (same fix round):** after the stub, TND compiled
but tallied **73/50** — the 3 new `hit_test` tests failed in the no-js
build (`evaluate_js` errors "JavaScript is disabled in this build").
The 3 tests + their exclusive helpers (`eval_str`, `FOCUS_HTML`,
`focus_engine_with`, `active_id`, `active_tag`, `focus_count`) are now
gated with `#[cfg(feature = "js")]` (the `#[test]`-then-`#[cfg]`
placement matches the `js.rs` convention). Re-run: **TND 73/47**,
`hit_test` 7/7. The 2 pre-existing M37 js-dependent failures in the
same suite stay ungated (part of the standing 47 baseline — not this
milestone's to change). See §5.5.

**Tally-validity note:** the default/realtext/nodefault phases ran
before the §5.4 stub and §5.5 cfg-gating edits. Both edits are confined
to `#[cfg(not(feature = "js"))]` code and `#[cfg(feature = "js")]`
attributes, which the js-enabled phases do not compile — so their
tallies stand. The `hit_test` 7/7 re-run after the edits (log
`unit-hit-test.log`) confirms the js side is unchanged.

### §6.6 Regressions / raw / Gate 3

- Regressions: **145/145, 0 failed** (M125 143 + the 2 new click-focus
  gates, both passing inside the run). Log `regressions-out.log`.
- Raw: **14/14**. Log `raw-out.log`.
- Gate 3: **23/23**. Log `gate3-out.log`.

### §6.7 Probes

- Modern probe, BiDi: **11/11** (`"firstFailure":null` on all 11
  sites), exit 0. Log `probe-bidi.log`.
- Modern probe, CDP: **11/11**, exit 0. Log `probe-cdp.log`.
- Old probe (example / HN / Wikipedia): **3/3 as-run**, exit 0. Log
  `probe-old.log`. Wikipedia leg: goto 8,599 ms, innerText 109,512,
  textContent 146,788 (= baseline).

### §6.8 JS-compat cross-check

- BiDi `jscompat-bidi.mjs`: **71 passed / 1 failed / 8 deferred**
  (exit 1 — `ok:false` because of the one remaining failure).
  Log `jscompat-bidi.log`.
- CDP `jscompat-cdp.mjs`: **71 passed / 1 failed / 8 deferred**,
  identical. Log `jscompat-cdp.log`.
- The only remaining failure on both paths is **F1 (window.onerror)** —
  M128. F2 (click-to-focus) passes; the deferred 8 are unchanged
  (classList, outerHTML, XMLSerializer, firstElementChild,
  import.meta.resolve, import maps, cross-origin modules,
  navigator.userAgent/platform).

## §7 Parent verification

Parent-verified 2026-11-23 03:28–04:29 WIB. Verdict: **DONE — M126
is green on every gate and every suite, with numbers identical to
the builder's on every tally.** F2 (click-to-focus) is closed; the
only remaining JS-compat failure on either path is F1
(window.onerror) — M128.

### §7.1 Code reads (parent, own reads)

- `focus_node` (`crates/veyra-js/src/runtime.rs:3406`): one line —
  `crate::bindings::focus_element(&self.state, target, &mut self.context)`.
  The doc comment carries the §5.1 correction. The no-js stub
  (`runtime.rs:4299`) is a no-op, matching the existing stub pattern
  (`dispatch_click`, `dispatch_mouse_event`, `dispatch_touch_event`).
- Pressed arm (`crates/veyra-engine-api/src/lib.rs:4025–4040`):
  `let not_prevented = dispatch(self, "mousedown"); if not_prevented {
  runtime.focus_node(&target) }` — focus happens AFTER the mousedown
  dispatch returns, so listeners (including `preventDefault`) run
  first. The Released arm is untouched; `dispatch_click` (:3881) is
  still `dispatch_event(node, "click")` only.
- The stale comment at `lib.rs:3962` is updated — "No focus change is
  made (Veyra has no focus model — recorded deviation)" is gone; the
  comment now describes the M126 behavior, including the no-focus
  without a runtime.
- Subtlety checked: in the no-runtime fallback the dispatch closure
  returns `true`, so `not_prevented` is true — but the following
  `tab_js().runtime_mut()` returns `None` again, so no focus happens.
  Correct.
- `focus_element` / `is_focusable` / blur / change / selection: no
  change (verified by reading `bindings.rs:751–860`).

### §7.2 Spec verification (parent, live standards, 2026-11-23)

- HTML Standard §6.6.2 (interaction.html, read live): "When a user
  activates a click focusable focusable area, the user agent must run
  the focusing steps on the focusable area with *focus trigger* set to
  '`click`'." — the builder's §2.1(1) citation is verbatim.
- Same section, note, verbatim: "Note that focusing is not an
  activation behavior, i.e. calling the `click()` method on an element
  or dispatching a synthetic `click` event on it won't cause the
  element to get focused." — the builder's §2.1(2) citation is
  verbatim, and it is why `dispatch_click` stays unfocused. (The
  builder cites §6.6.4 for these; the live standard numbers this
  material §6.6.2 — same text, section-number drift in the
  living standard. Recorded here, not a defect.)
- The canceled-mousedown → no-focus rule comes from the Pointer
  Events note (§2.1(1)) and is pinned by gate check 7 on both
  drivers, not by a citation alone.

### §7.3 Plan corrections adjudicated

- **(a) The seam MUST be `pub`, not `pub(crate)`.** The plan's seam
  was wrong on visibility: `BoaRuntime` lives in `veyra-js`, the
  caller in `veyra-engine-api` — a different crate. The first build
  failed with E0624, the builder fixed it, and the comment documents
  why. The plan is corrected on the record here.
- **(b) Gate check 2 must use raw `keyboard.type`.** The negative
  control caught the flaw: `page.type` focuses first, so check 2
  passed 1/9 on the unmodified tree. Raw `keyboard.type` is the
  user-visible proof from Testing #3. Round 2 negative control:
  **0/9 both drivers**.
- **(c) CDP check 6 uses `page.mouse.click`.** Playwright's
  `locator.click` waits 30 s for a disabled input to become
  actionable (observed in the first CDP run). `page.mouse.click` is
  the direct Input path. BiDi keeps `page.click` (no such wait).
- **(d) No-js stub + cfg-gating.** The battery caught both: the first
  TND failed to COMPILE (E0599, no `focus_node` in the no-js impl)
  and then tallied 73/50 (3 new `hit_test` tests js-dependent).
  Both fixed before the suites below ran; the parent's from-scratch
  battery (attempt 2, below) independently confirms the final
  tallies, which also confirms the builder's §6.5 tally-validity
  note (the js-enabled phases ran before those two edits, and both
  edits are confined to `#[cfg(not(feature = "js"))]` code and
  `#[cfg(feature = "js")]` attributes).

### §7.4 Builds (parent, own runs)

- Debug + release: exit 0, exactly the 3 pre-existing warnings
  (`grep -c "^warning"` = 4 including the summary line).
  Logs `build-debug.log`, `build-release.log`.
- `hit_test` own run: **7/7** (4 pre-existing + 3 new).
  Log `unittests-hit-test.log`.

### §7.5 Gates (parent, own runs, fixed tree)

- BiDi `puppeteer-click-focus-bidi.mjs`: **9/9, exit 0**.
  Log `gate-bidi.log`.
- CDP `playwright-click-focus.mjs`: **9/9, exit 0**.
  Log `gate-cdp.log`.
- Gate scripts read by the parent: check 2 uses raw
  `page.keyboard.type` (:129 BiDi / :119 CDP), CDP check 6 uses
  `page.mouse.click` at the element's centre (:155), check 9 uses
  JS `el.click()` (:182 BiDi). `hit_test.rs` has 7 `#[test]`s,
  cfg-gated.

### §7.6 Battery (parent, own runs — attempt 2, from scratch)

Attempt 1 (started 03:28:56 WIB) was killed by a VM restart
mid-nodefault (default + realtext had exited 0); per the standing
rule those partial tallies were discarded and the battery was
re-run from scratch. Attempt 2 (04:00:40–04:09:12 WIB), exit 0:

- Default: **1572 passed / 0 failed** (M125 1569 + 3 new engine tests).
- Realtext: **1592 passed / 0 failed** (M125 1589 + 3).
- Nodefault: **1572 passed / 0 failed** (M125 1569 + 3).
- Stub: **52/0**.
- True-nodefault: **73 passed / 47 failed, exit 101 (expected)** —
  the failure lists are byte-identical to M125 (diff of the sorted
  failure names: empty).
- Fuzz: **2000/2000 iterations, 0 panics**, slowest 12,935 µs (#0).
- M11: **✓✓** (`m11_style_hashes_unchanged` 1/1,
  `m11_geometry_hashes_unchanged` 1/1).
- Cross-check: **4861/47** — exactly the predicted +9 vs M125
  (4861 = 4852 + 3×3). No flakes in any phase.
- Logs `battery-{default,realtext,nodefault,stub,true-nodefault}.log`,
  `fuzz.log`, `battery-m11-{style,geometry}.log`,
  `battery-progress.txt`.

### §7.7 Regressions / raw / Gate 3 (parent, own runs)

- Regressions: **145/145, 0 failed** (M125 143 + the 2 new
  click-focus gates, both passing inside the run). Exit 0.
  Log `regressions-out.log`.
- Raw: **14/14**, exit 0. Log `raw-out.log`.
- Gate 3: **23/23**, exit 0. Log `gate3-out.log`.

### §7.8 Probes (parent, own runs)

- Modern probe, BiDi: **11/11** (`firstFailure: null` × 11),
  exit 0. Log `probe-bidi.log`.
- Modern probe, CDP: **11/11**, exit 0. Log `probe-cdp.log`.
- Old probe (example / HN / Wikipedia): **3/3 as-run**, exit 0.
  Log `probe-old.log`. Wikipedia leg: goto 7,212 ms, innerText
  109,512, textContent 146,788 (= baseline).

### §7.9 JS-compat cross-check (parent, own runs)

- BiDi `jscompat-bidi.mjs`: **71 passed / 1 failed / 8 deferred**
  (exit 1 — `ok:false` because of the one remaining failure).
  Log `jscompat-bidi.log`.
- CDP `jscompat-cdp.mjs`: **71 passed / 1 failed / 8 deferred**,
  identical. Log `jscompat-cdp.log`.
- The only remaining failure on both paths is **F1
  (window.onerror)** — M128. F2 passes on both paths; the deferred
  8 are unchanged.

### §7.10 Risks and follow-ups

- **Click-focusable vs focusable.** The standard distinguishes them:
  an element can be focusable but not click focusable (e.g. a
  non-editable form control in some user agents, a negative-integer
  `tabindex` in others — §6.6.2). Veyra's `is_focusable` is the
  single predicate for both `element.focus()` and the mouse path.
  That is the M126 scope and it matches the Testing #3 expectation;
  a click-focusable refinement (per-element / per-platform) is a
  follow-up, not a defect in this milestone.
- **`tabindex="-1"`:** `is_focusable` treats any `tabindex` as
  focusable, so a `tabindex="-1"` element focuses on click. The
  standard says `-1` "indicates that the author would prefer the
  element to be click focusable but not sequentially focusable" —
  so this behavior is spec-consistent. Recorded, not a defect.
- **Focus on mousedown vs `focus` event order vs the click default
  action:** the focus step runs after the mousedown dispatch and
  before the Released arm's click dispatch, so `focus`/`focusin`
  precede the click default action (M66 toggle/submit) — the same
  order Chrome produces. No gate pins this ordering explicitly;
  gate checks 1–3 pin the events themselves.
- Nothing else in this milestone needs a follow-up. The next
  milestone in the chain is M127 (G2 race).

## §8 Logs

Builder logs: `~/workspace/m126-logs/`

- `build-debug.log`, `build-release.log` — debug + release builds
  (fixed tree, exit 0, 3 pre-existing warnings).
- `build-debug-negative.log`, `build-debug-negative2.log` — debug builds
  of the negative-control tree (exit 0; `focus_node` unused there).
- `lib.rs.fixed` — byte-identical backup of the fixed
  `crates/veyra-engine-api/src/lib.rs` used for the restore check.
- `gate-bidi-fixed.log`, `gate-cdp-fixed.log` — first fixed-tree gate
  runs (9/9 both). Note: the first CDP run failed at check 6 with the
  §5.3 30 s `page.click` timeout on the disabled input; that failure
  is recorded in §5.3/§6.2, but its log output was overwritten when
  the fixed script was re-run into the same file (9/9).
- `gate-bidi-restore.log`, `gate-cdp-restore.log` — post-restore re-runs
  (9/9 both).
- `gate-bidi-negative.log`, `gate-cdp-negative.log` — negative control,
  round 2 (exit 1, 0/9 both).
- `unit-hit-test.log` — `hit_test` 7/7 (re-run after the §5.5
  cfg-gating; the first run is overwritten by the same file — same
  result, 7/7).
- `battery-true-nodefault.log` — TND **73/47** (re-run after the §5.4
  stub + §5.5 gating; the first, compile-failing run's log was
  overwritten by the re-run — the E0599 error text is quoted in
  §6.5).
- `battery-stub.log` — stub **52/0** (re-run after the §5.4 stub edit).
- `probe-bidi.log` (11/11), `probe-cdp.log` (11/11),
  `probe-old.log` (3/3).
- `jscompat-bidi.log`, `jscompat-cdp.log` — **71/1/8 both paths**.
- `regressions-out.log` (145/145), `raw-out.log` (14/14),
  `gate3-out.log` (23/23), `battery-out.log` (battery exit 0),
  `battery-progress.txt` (phase timestamps).
