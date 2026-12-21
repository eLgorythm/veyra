# M126 — click-to-focus: a mouse press focuses the hit target (2026-11-23)

## §0. Summary

Testing #3 (JS compat, Finding F2) proved a mouse click never
moves focus: after clicking a text input, `document.activeElement`
stays the body and `keyboard.type` types nowhere (until JS
`element.focus()` is called, after which typing works fully).
Chrome focuses the hit target on mousedown. The fix is small
and local: in `Engine::dispatch_mouse_event`, after dispatching
`mousedown`, focus the hit target when it is focusable and the
mousedown's default was not prevented — using the `focus_element`
that `element.focus()` already uses. No new focus model, no new
event machinery, no change to `focus_element` itself.

## §1. Problem + evidence

- Finding F2 (`docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`, §I/D,
  verified by the testing-side parent): BiDi and CDP both fail
  "(D) mouse click moves focus to the clicked input"
  identically. After M125 the cross-check is `70 passed / 2
  failed / 8 deferred`; the two remaining failures are F1
  (M128) and F2 (this milestone).
- Repro (from `jscompat-bidi.mjs` / `jscompat-cdp.mjs`, check
  `(D)`): click the input via the driver, read
  `document.activeElement` (body, not the input), type via the
  driver — nothing lands in the input. The same script after a
  JS `input.focus()` types correctly, so the keyboard path and
  the focus model both work; only the mouse→focus link is
  missing.

## §2. Design (as audited by the parent)

### §2.1 The smoking gun

`Engine::dispatch_mouse_event`
(`crates/veyra-engine-api/src/lib.rs:3969`) hit-tests with
`element_from_point` and dispatches `mousemove` / `mousedown` /
(`mouseup` + `click` + optional `dblclick`) through the JS
runtime (`tab_js().runtime_mut()`) or the Rust-only fallback
when there is no runtime — and then calls `after_js()`. It
never focuses. Its own doc comment says so verbatim
(`lib.rs:3962`): "No focus change is made (Veyra has no focus
model — recorded deviation)". That comment is now stale and
MUST be updated by this milestone to describe the new
behavior.

### §2.2 The focus machinery already exists

`focus_element` (`crates/veyra-js/src/bindings.rs:794`,
`pub(crate)`) is what `element.focus()` calls, and Testing #3
proved it works end to end:

- Returns early unless `is_focusable(node)` (`bindings.rs:751`:
  `input`/`textarea`/`select`/`button` unless `disabled`,
  `a[href]`, anything with `tabindex` or `contenteditable`)
  AND `is_connected_node(node)`.
- No-op when the node is already focused (`Rc::ptr_eq` on
  `active_element`) — so a second click on the focused input
  fires no `focus`/`focusin`.
- Blurs the current element first (`blur_focused`: `change` if
  an input's value moved since focus, then `focusout`, then
  `blur`).
- Preserves a pre-focus input selection (M66 — focus does NOT
  touch selection; `value_at_focus` is recorded).
- Sets `active_element` (shared `HostState`, `runtime.rs:1012`)
  and dispatches `focus` (non-bubbling) + `focusin`
  (bubbling).

Do NOT change `focus_element`, `is_focusable`, or the
selection/blur behavior in this milestone. (In particular: do
not "fix" `tabindex="-1"` handling — `is_focusable` as written
is the scope for M126; any refinement is a follow-up.)

### §2.3 The seam (builder must wire it; parent verified the shape)

`focus_element` is `pub(crate)` in `bindings.rs`, and the
engine crate reaches the runtime only through
`tab_js().runtime_mut()` (the same `&mut BoaRuntime` the
dispatch closure already uses). There is NO `BoaRuntime`
focus method today (grep `focus` in `runtime.rs` shows only
`InputState` fields). The natural seam, to be added in
`crates/veyra-js/src/runtime.rs` (same crate, so
`pub(crate)` is reachable): a method on `BoaRuntime` — e.g.
`pub(crate) fn focus_node(&mut self, node: &NodeRef)` — that
calls `crate::bindings::focus_element(&self.state, node,
&mut self.context)`. The engine then calls it from
`dispatch_mouse_event` via the same `tab_js().runtime_mut()`
pattern as the dispatch closure. If the runtime is absent
(the Rust-only fallback path), there is no focus state at
all — no focus happens there, and the eval doc records that
(the driver paths always have a runtime; the fallback is
tests-only).

### §2.4 The rule (pin this before writing the gate)

In the `MouseEventKind::Pressed` arm, AFTER dispatching
`mousedown`:

1. The dispatch closure already returns `bool` — `true`
   when the event's default was NOT prevented
   (`BoaRuntime::dispatch_mouse_event`, `runtime.rs:3407`,
   returns the `dispatch_event_at_node` result; the M66
   comment at :3446 proves the meaning: "the click default
   action runs only for a `click` whose default was NOT
   prevented"). So: **if the mousedown dispatch returns
   `false` (prevented) → do NOT focus.** This is the
   gate-able detail Chrome gets right and the audit named.
2. Otherwise, if the hit target is focusable → focus it via
   the §2.3 seam. `focus_element` itself re-checks
   focusability/connectedness, so the engine-side check is a
   cheap pre-filter, not a second source of truth.
3. Focus happens on mousedown, NOT on click: the `Released`
   arm (`mouseup` + `click` + `dblclick`) gains no focus
   code. A click on an already-focused element fires no
   `focus`/`focusin` (the `ptr_eq` no-op, §2.2).

### §2.5 `dispatch_click` / JS `el.click()` — verify from the spec, gate what it says

`Engine::dispatch_click` (`lib.rs:3881`) is `dispatch_event(node,
"click")` only — no focus. It is the engine-level synthetic
click (used by the `js.rs` / `inline_scope_chain.rs` engine
tests and by JS `el.click()` through the runtime). The builder
MUST verify from the live standard (HTML Standard and/or UI
Events — cite the exact section in the eval doc) whether
`HTMLElement.click()` moves focus to a focusable target, and
then EITHER wire the same focus step into `dispatch_click`
and gate it, OR record the spec's answer with the citation
and leave `dispatch_click` unfocused. Do not guess, and do
not import Chrome behavior without a spec citation. The
PRIMARY gate is the driver mouse click (F2); the `el.click()`
question is a secondary, spec-decided check.

### §2.6 Spec citations (builder MUST verify from the live standard)

- **Focus on mousedown**: the section of the UI Events /
  HTML Standard that says a mouse press focuses the hit
  target (and that a canceled mousedown does not). Cite the
  exact section(s) in the eval doc (§2.1 of the eval), one
  line per claim, no uncited spec claims (M119/M124/M125
  precedent: verify from the live standard).
- **`el.click()` focus**: the `HTMLElement.click()` steps
  (§2.5) — cite the section and the verdict.

### §2.7 Non-goals

- `mouseover` / `mouseenter` / `mouseout` / `mouseleave` /
  `PointerEvent` — already recorded as separate scope in the
  `dispatch_mouse_event` doc comment; NOT this milestone.
- Touch focus, keyboard Tab navigation, focus-visible /
  `:focus` styling, `tabindex="-1"` refinement.
- Any change to `focus_element`, `is_focusable`, blur/change
  ordering, or selection behavior.
- Any of the other findings (M127–M130).

## §3. Implementation steps

1. The seam (§2.3) + the Pressed-arm focus (§2.4) + the
   `dispatch_click` verdict (§2.5) + the spec citations (§2.6)
   + the stale-comment update (§2.1).
2. Gates (§4.1): two small driver scripts (BiDi + CDP, in the
   regressions globs), green on the fixed tree; negative
   control (fail on the unmodified tree) recorded.
3. Engine test if the existing harness makes it trivial (the
   `engine-api/tests/js.rs` harness already uses
   `dispatch_click`; a `dispatch_mouse_event` test needs a
   hit-testable layout — the builder decides whether a trivial
   seam exists; if none, the driver gates are the proof,
   recorded explicitly in the eval doc). Do NOT invent a new
   harness for this milestone.
4. Full verification battery (§4.2) on the final tree. **Never
   edit sources while the battery runs** (M121 lesson).

## §4. Gates

### §4.1 Gate 1 — click-to-focus, permanent regressions (driver)

- `crates/veyra-bidi/tests/client/puppeteer-click-focus-bidi.mjs`
  (in the `puppeteer-*.mjs` glob) and
  `crates/veyra-devtools/tests/client/playwright-click-focus.mjs`
  (in the `playwright-*.mjs` glob). Local `data:`-URL or
  loopback fixture (no live network): a page with two text
  inputs, a button, a disabled input, a plain `<div>`, and an
  `a[href]`; assert, on each driver —
  1. Click text input A → `document.activeElement` is A;
     `focus` + `focusin` fired once each (count via listeners
     installed before the click).
  2. Typing via the driver AFTER the click lands in A (CDP
     `keyboard.type` / BiDi `input.performActions` key) —
     this is the user-visible proof from Testing #3.
  3. Click input B → A blurs (`focusout` + `blur` fire on A;
     `change` fires on A only if its value moved since focus)
     and B is focused.
  4. Click the button → `activeElement` is the button.
  5. Click the plain `<div>` → `activeElement` unchanged
     (stays whatever it was).
  6. Click the disabled input → no focus (`activeElement`
     unchanged, no `focus` event).
  7. `mousedown` `preventDefault` (listener installed on the
     input) → click does NOT focus (`activeElement`
     unchanged, no `focus` event) — the §2.4 gate-able
     detail.
  8. Click the already-focused input again → no second
     `focus`/`focusin` (the `ptr_eq` no-op).
  9. `el.click()` behavior — per the §2.5 spec verdict
     (gate what the spec says; if the spec says it focuses,
     assert focus + the events; if not, assert no focus and
     cite the section in the gate's comment).
- Negative control: both scripts MUST fail on the unmodified
  tree (clicks never focus → checks 1–4 fail, typing goes
  nowhere); record the failure in the eval doc.
- The JS compat scripts (`jscompat-bidi.mjs` / `jscompat-cdp.mjs`)
  already encode the fixed expectation — after this milestone
  their F2 checks pass (expect 71 passed / 1 failed / 8
  deferred); the parent will re-run them as a cross-check, not
  as the gate (they are NOT in the regressions globs).

### §4.2 Gate 2 — full parent verification suite (parent runs these)

Builds debug + release exit 0 (warnings = the 3 pre-existing
only); battery default/realtext/nodefault/stub/TND/fuzz/M11;
regressions; raw; Gate 3; modern probes 11/11 both drivers;
old probe 3/3 as-run. **Battery tallies:** if the builder adds
engine tests, the tallies move by exactly that count × 3 phases
(same discipline as M122–M125) — report the exact numbers; if
the delta differs, stop and investigate. If no engine tests
are added, tallies must match M125 exactly
(1569/1589/1569/52, cross-check 4852/47). Regressions move
143 → **145** (the two new scripts: +1 bidi glob, +1 devtools
glob) — verify the count, do not wave it through.

## §5. Risks

- **Focus before mousedown listeners run:** bounded by §2.4
  — focus happens AFTER the mousedown dispatch returns, so
  listeners (including `preventDefault`) run first. If any
  test shows `focus` firing before a mousedown listener, the
  milestone is RED.
- **Double focus events on one press:** bounded by §2.2 —
  `focus_element` no-ops when already focused, and focus
  happens only in the Pressed arm, never in Released. Gate
  checks 1 and 8 pin both.
- **Blur/change side effects on click-away:** `blur_focused`
  fires `change` when the value moved since focus — that is
  existing, gated M38/M66 behavior, not new. Gate check 3
  asserts the blur events and the conditional `change`.
- **The no-runtime fallback:** no focus state exists there by
  design (§2.3). If a driver path ever reaches the fallback,
  that is a separate defect, not this milestone's.

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§133**, ARCHITECTURE **§3.129**.
Eval doc: `docs/CLICK_TO_FOCUS_EVALUATION.md` (§§0–6 builder,
§7 parent, §8 logs). Builder logs `~/workspace/m126-logs/`;
parent logs `~/workspace/m126-logs-v/`. **Builder logs live in
`m126-logs/`, NEVER in `m126-logs-v/`.** Copy ALL drivers from
`~/workspace/m125-logs-v/` and update the hardcoded `L=` in
EVERY one FIRST, then diff all of them against the previous
milestone's. The `L=` line is `L=$HOME/workspace/m126-logs` —
read the `grep ^L=` output itself before running suites
(M119/M120/M121/M122 lesson).

## §7. [PARENT — to be written by the parent agent]

## §8. [LOGS — builder fills in paths + commands]
