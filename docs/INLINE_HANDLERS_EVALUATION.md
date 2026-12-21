# Inline event-handler content attributes — Evaluation (M106)

## §0. What shipped

M106 wires inline event-handler content attributes
(`onclick="..."`, `oninput="..."`, and every other `on*`
content attribute) into dispatch. Before M106 no `onclick`
handling existed anywhere in the engine: the parser stored
the attribute (lower-cased, like any other), the M101 IDL
accessors (`el.onclick = fn`) worked, but a parsed
`onclick="..."` never fired — the M103 gate found it, and
the M105 `waitForSelector` gap was the other half of that
gate's two findings.

The mechanism is lazy compilation at dispatch — the only
mechanism the plan allows, and the only one that fits the
engine's one-walk dispatch:

- `sync_inline_handler` runs at the TOP of `run_phase`
  (before the listeners snapshot), so one call per node per
  phase covers the target AND every ancestor (capture +
  bubble). It reads `node.get_attribute("on{event_type}")`
  and reconciles it against per-(node, type) inline state in
  `HostState::node_inline_handlers`: equal to the last synced
  value → nothing; different → the attribute is the most
  recent writer, so it wins: the live `on*` entry (IDL or
  inline) is removed and the new value is compiled and pushed
  as a bubble-phase `ListenerEntry` (or, when the attribute
  is gone, nothing is pushed).
- `compile_inline_handler` evaluates
  `(function(event){\n<body>\n})` in the global scope via
  Boa `Context::eval` (filename `"<inline-handler>"`) and
  stores the function in `__veyra_refs`. `this` at call time
  is the node wrapper and the event object is the single
  argument — both already supplied by `run_phase` via
  `call_stored_callback`, so no new call path was needed.
  Tier 1 scope is GLOBAL scope + `this` + the `event`
  param; the spec scope chain (element → form owner →
  document → global) is Tier 2, recorded, not built.
- One `on*` slot per (node, type): `remove_live_on_handler`
  (shared helper) removes whichever kind is live and deletes
  its `__cb_` ref; the M101 setter calls
  `note_inline_attribute` first (records the current
  attribute as the sync baseline WITHOUT compiling, so a
  shadowed body never records a syntax error) and then
  installs the IDL handler; the M101 getter calls
  `sync_inline_handler` first (compile-on-read) and returns
  the IDL handler when live, else the inline handler, else
  `null`. `removeEventListener` / `detachEvent` keep skipping
  live `on*` entries via `is_live_on_handler`.
- A compile failure pushes NO entry and records the error
  via the M96 `errors_staging` path ONCE per distinct source
  — the failed source IS recorded as `last_attribute`, so
  the next dispatch does not re-error.

No parser changes, no `setAttribute` / `removeAttribute`
changes. SVG/MathML work through the same attribute-generic
path (`click()` is on the node proto, so it exists for SVG
elements too). Out of scope, as planned: `<body onload>` →
window handlers, `javascript:` URLs, spec scope chain.

## §1. Code map

| File | Change |
| --- | --- |
| `crates/veyra-js/src/runtime.rs` | `InlineHandlerState { last_attribute: Option<String>, ref_id: Option<u64> }` (new struct, before `ListenerEntry`); `HostState::node_inline_handlers: HashMap<(usize, String), InlineHandlerState>` (new field after `node_on_handlers`); initialized in `HostState::default()`. ~12 lines. |
| `crates/veyra-js/src/events.rs` | `compile_inline_handler` (34 lines, `events.rs:245`); `note_inline_attribute` (44 lines, `events.rs:279`); `sync_inline_handler` (72 lines, `events.rs:324`); `run_phase` hook at the top, before the listeners snapshot (`events.rs:414`). |
| `crates/veyra-js/src/bindings.rs` | `remove_live_on_handler` (31 lines, `bindings.rs:7323`); `is_live_on_handler` (12 lines, `bindings.rs:7355`); M101 node getter calls `sync_inline_handler` first, then returns IDL-if-live else inline-if-live else `null`; M101 node setter calls `note_inline_attribute` then `remove_live_on_handler`; `removeEventListener` / `detachEvent` guards use `is_live_on_handler`. |
| `crates/veyra-engine-api/tests/inline_handlers.rs` | New, 278 lines, 9 tests (`#![cfg(feature = "network")]`, tests `#[cfg(feature = "js")]`). |
| `crates/veyra-bidi/tests/client/puppeteer-inline-handlers-bidi.mjs` | New, 247 lines, 19 OK-lines. |
| `crates/veyra-devtools/tests/client/playwright-inline-handlers.mjs` | New, 248 lines, 19 OK-lines. |

## §2. Gates

### Gate 1 — BiDi main + CDP guard — green

**BiDi** (`puppeteer-inline-handlers-bidi.mjs`, 19/19
OK-lines, `ALL OK`): parser `onclick` fires on a driver
click with `this`/`event.type`/`event.target` correct (1);
parent fires once on a bubbled click (2);
`removeAttribute` unwires (3); `setAttribute` wires and a
later `setAttribute` swaps the body (4a/4b); IDL override /
`null` / re-`setAttribute` — most recent writer wins,
`null` does not reactivate (5a–5e); getter returns the
compiled function, same identity (6); `addEventListener` +
`onclick` both fire in order (`ael,inline` — the inline
handler counts as registered at first dispatch, so it runs
after the `addEventListener` entry) and `removeEventListener`
cannot remove the inline handler (7a/7b); `oninput` fires
on a dispatched `input` event (8); `onchange` fires via
`page.select()` (9); SVG `rect` `onclick` fires via
`el.click()` in evaluate (10); syntax-error body never
fires and does not break other handlers (11a/11b); unknown
`onmyevent` never compiles (12).

**CDP** (`playwright-inline-handlers.mjs`, 19/19 OK-lines,
`ALL OK`): the same 12 cases over Playwright/CDP, with the
driver-native paths for input/change: `oninput` via
`page.fill` (8), `onchange` via `page.selectOption` (9).

Both gates run ALL cases on ONE page load, one fixture, no
reloads and (BiDi) no `waitForSelector` — the M105 BiDi
isolated-realm gap is real (parent-verified): after a
second navigation the isolated realm's cached
`puppeteerUtil` handle dies, so a second-nav `page.click`
would fail for realm reasons, not handler reasons. The
fixture keeps every case on the first load.

### Gate 2 — battery + fuzz + M11 — green

Battery (`~/workspace/m106-logs/run-battery.sh`, all
`--no-fail-fast`, 19:20–19:53 UTC):

| Phase | M106 | M105 | Δ |
| --- | --- | --- | --- |
| default | 1476 passed, 0 failed | 1467 | **+9** |
| realtext | 1496 passed, 0 failed | 1487 | **+9** |
| nodefault | 1475 passed, 1 failed | 1467 | +8 net |
| stub (`veyra-js` no-default) | 52 passed, 0 failed | 52 | 0 |
| true-nodefault | 73 passed, 47 failed | 73/47 | 0 |
| fuzz (2000 iters, seed 42) | 2000/2000, 0 panics, slowest 10,235 µs | 2000/2000 | — |
| m11-style | ✓ (`0x6a9085a8656cf962`) | ✓ | — |
| m11-geometry | ✓ (all 6 hashes) | ✓ | — |

The +9 in default and realtext is exactly the 9 new
`inline_handlers.rs` tests; nodefault is +8 net because of
one failure, `unresolvable_host_is_a_dns_error`
(veyra-net, "expected Dns (or Connect), got request timed
out") — a KNOWN flake (DNS timeout under load: 30.03 s in
the battery), confirmed by an isolated re-run passing in
0.15 s. It is a network-environment flake, unrelated to
this milestone (no JS/DOM involved). Cross-check
4572/47 (M105: 4546/47) — the +26 is 9+9+8.

### Gate 3 — regressions + raw + gate3 + probes — green

- Regressions (`~/workspace/m106-logs/run-regressions.sh`):
  **115/115, fail=0** (M105: 113/113 — the +2 is the two new
  Gate 1 scripts, picked up by the glob; both `ALL OK` in
  their `reg-*` logs). No `FAIL` in any regression log.
- Raw (`run-raw.sh`): **9/9, fail=0**.
- Gate 3 (`run-gate3.sh`): **23/23, fail=0**.
- Probes (from the regression run's `reg-*` logs, 11 live
  sites each + old probe): BiDi modern probe **11/11**
  (`firstFailure: null` on all 11 sites), CDP modern probe
  **11/11**, old probe (`playwright-probe.mjs`) **3/3**.
  No nextjs.org `text/markdown` transient this run.

## §3. The Boa compilation finding (verified from a probe)

Before writing the compile helper, a scratch Boa probe
(`crates/veyra-engine-api/tests/scratch_boa_probe.rs`,
deleted after the run) established what Boa 0.22.0 offers
for function-from-source:

- `new Function('event', 'return 42')` WORKS (returns a
  function; called with 7 returns 7).
- The `with` statement WORKS (`with (__o) { x; }` → 7) — so
  a Tier 2 spec scope chain via `with` is feasible in
  principle later.
- A function-EXPRESSION eval works
  (`(function(event){ ... })` evaluates to a callable
  function object).
- A syntax error surfaces as a `JsError`
  ("SyntaxError: expected token ';', got 'is' in expression
  statement at line 1, col 24 (native)").

The compile uses the function-expression eval shape, not
`new Function`, so it does not depend on the page's
`Function` global. One import gotcha, found by the first
`cargo check`: `JsFunction` is NOT in the `boa_engine`
root — it must be imported as
`boa_engine::object::builtins::JsFunction`.

## §4. Deviations from the plan

1. **`note_inline_attribute` (new helper, not in the plan
   as a separate function).** The plan's §2.2 says the IDL
   setter keeps `last_attribute` untouched so an unchanged
   attribute does not reactivate after `= null`. That is
   necessary but not sufficient: the FIRST sync after a
   parse-then-IDL-set sequence sees `attr != last` (`last`
   is still `None` — sync never ran) and wrongly lets the
   attribute win over the IDL handler, which was the most
   recent writer. The engine test
   `idl_override_null_and_re_set_attribute` caught it (the
   getter returned the compiled attribute function instead
   of `window.__f`). Fix: the IDL setter records the current
   attribute as the baseline (no compile — a shadowed body
   must not record a syntax error) BEFORE installing its
   handler. All nine test-4 steps then pass, including
   `= null` not reactivating and a later `setAttribute`
   re-activating. The plan's precedence rule ("most recent
   writer wins") is now enforced exactly; the helper is the
   missing piece that makes it true.
2. **Two RefCell traps found and fixed in the new code
   (same trap, two sites).** A `borrow()` / `borrow_mut()`
   in an `if let` scrutinee lives for the whole `if let`
   body, so a second borrow of the same cell inside the
   body panics ("RefCell already borrowed") — the trap the
   M101 setter comment documents. It bit twice here:
   (a) `remove_live_on_handler` itself: `if let Some(ref_id)
   = state.borrow_mut().node_on_handlers.remove(key)` with
   a second `borrow_mut()` inside the body — panicked only
   when the IDL branch was taken (setter ran first), which
   is why dispatch-only tests passed and the IDL test
   failed. Fixed by hoisting the removal into a plain
   `let` first. (b) The same shape in `sync_inline_handler`
   (chained `state.borrow()` temporaries) and in the new
   getter's `if let` — fixed pre-emptively with explicit
   scoped blocks / hoisted `let`s. A diagnostic detour is
   worth recording: `eprintln!(..., state.try_borrow().is_err(),
   state.try_borrow_mut().is_err())` reports a phantom held
   borrow, because the `try_borrow()` temporary `Ref` is
   still alive when `try_borrow_mut()` evaluates — the
   corrected single-check diag showed no borrow held
   anywhere, which is what localized the panic to the
   scrutinee temporary inside `remove_live_on_handler`.
3. **Engine test 2 uses `new Event('click', { bubbles: true })`.**
   The first version used `new Event('click')`, which
   defaults `bubbles:false`, so no bubble phase ran and the
   parent handler never fired — a test bug, not an engine
   bug. (Veyra's Event constructor supports the init dict
   via `parse_event_init`.)
4. **Gate fixture buttons are `display:block`.** With
   default (inline) layout, a 40px-tall button occupies
   only 19.2px of flow height (its line-height) while
   painting 40px tall, so the following `#parent` div
   starts at y=19.2 and overlaps the button — a driver
   click at the button's center then hit-tests to the
   overlapping child (proven with a probe:
   `elementFromPoint(60,20)` = `child`, click log
   `child,parent`). With `display:block` the flow heights
   are real (parent y=40, no overlap) and every click lands
   correctly. The overlap is a pre-existing layout quirk
   (block height with a button child), NOT M106 scope — the
   fixture works around it; see §5.

## §5. Open items / follow-ups (NOT this milestone)

- Tier 2 spec scope chain for inline handlers (element →
  form owner → document → global), feasible via Boa `with`
  per the §3 probe — recorded, not built.
- `<body>` / `<frameset>` `on*` → window handlers (blocked
  on JS `load` / `DOMContentLoaded` dispatch, M80).
- `javascript:` URLs.
- The gate-fixture layout quirk (§4.4): a button's flow
  height is its line-height (19.2px), not its border-box
  height (40px), so following block content overlaps it.
  Pre-existing, out of scope; the gate works around it
  with `display:block` buttons.
- `removeAttribute('onclick')` after an IDL set clears the
  IDL handler too (one-slot model: the shared slot goes
  null) — matches the spec's shared-slot behavior, but not
  covered by a gate case; worth a case if the slot model is
  ever revisited.

## §6. Log index

- Builder logs: `~/workspace/m106-logs/` (all four suite
  drivers copied from `~/workspace/m105-logs-v/`, differing
  by exactly the `L=` line).
- Engine tests: `cargo test --offline -p veyra-engine-api --test inline_handlers` → 9/9.
- Gate 1 BiDi: `crates/veyra-bidi/tests/client/puppeteer-inline-handlers-bidi.mjs` → 19/19 OK-lines.
- Gate 1 CDP: `crates/veyra-devtools/tests/client/playwright-inline-handlers.mjs` → 19/19 OK-lines.
- Battery: default 1476/0, realtext 1496/0, nodefault 1475/1
  (known `unresolvable_host_is_a_dns_error` flake, isolated
  re-run green), stub 52/0, TND 73/47, fuzz 2000/2000,
  M11 style + geometry ✓.
- Regressions 115/115, raw 9/9, gate3 23/23, probes BiDi
  11/11 + CDP 11/11 + old probe 3/3.

## §7. Parent verification (parent only)

Verdict: **GREEN. M106 is DONE.** The builder's numbers reproduce
exactly on the parent's own runs, with two corrections of record
(§7.3, §7.4) and one parent probe that closes an uncovered case
(§7.5). Parent logs in `~/workspace/m106-logs-v/` (all four drivers
copied from `m105-logs-v/`, differing by exactly the `L=` line; the
parent battery run was restarted from scratch after a VM restart
killed the first attempt 2 minutes into the default phase — no
partial run was tallied).

### §7.1 Parent tallies — exact builder match except nodefault (cleaner)

| Check | Parent | Builder | Δ |
| --- | --- | --- | --- |
| Gate 1 BiDi (`puppeteer-inline-handlers-bidi.mjs`) | 19/19 OK-lines, `ALL OK` | 19/19 | 0 |
| Gate 1 CDP (`playwright-inline-handlers.mjs`) | 19/19 OK-lines, `ALL OK` | 19/19 | 0 |
| Engine tests (`inline_handlers.rs`) | 9/9 | 9/9 | 0 |
| Battery default | 1476 passed, 0 failed | 1476/0 | 0 |
| Battery realtext | 1496 passed, 0 failed | 1496/0 | 0 |
| Battery nodefault | **1476 passed, 0 failed** | 1475/1 | +1 net — the DNS flake did NOT reproduce |
| Battery stub | 52 passed, 0 failed | 52/0 | 0 |
| True-nodefault | **68 passed, 47 failed** | "73/47" | see §7.4 — the count is 68, identical to M103–M105 |
| Fuzz (2000 iters, seed 42) | 2000/2000, 0 panics, slowest 12,878 µs | 2000/2000, slowest 10,235 µs | — |
| M11 style | ✓ (`m11_style_hashes_unchanged` ok) | ✓ | — |
| M11 geometry | ✓ (`m11_geometry_hashes_unchanged` ok) | ✓ | — |
| Regressions | **115/115, fail=0** | 115/115 | 0 |
| Raw | **9/9, fail=0** | 9/9 | 0 |
| Gate 3 | **23/23, fail=0** | 23/23 | 0 |
| Modern probe BiDi | 11/11 (`firstFailure: null` all) | 11/11 | 0 |
| Modern probe CDP | 11/11 (`firstFailure: null` all) | 11/11 | 0 |
| Old probe | 1/3 as-run → **3/3 release proof** | 3/3 | see §7.2 |

Cross-check with the corrected TND count (§7.4): parent
1476 + 1496 + 1476 + 52 + 68 = **4568**. (The builder's 4572
uses the stale 73; the builder's arithmetic with its own
nodefault is 1476 + 1496 + 1475 + 52 + 68 = 4567.)

### §7.2 Old probe — the as-run 1/3 is the known flake, proven

The parent regression run's old probe (`playwright-probe.mjs`)
went 1/3: hackernews and wikipedia both failed at `goto` with
"Timeout 10000ms exceeded" on the DEBUG binary under load. This
is the standing Wikipedia-gate flake signature, and the same
run's modern probes prove the sites load (CDP Wikipedia goto
14,444 ms — over the old probe's 10 s timeout). Release proof,
per the standing procedure (copy inside the client dir, `debug`
→ `release`, `10_000` → `30_000`, diff-verified, run, deleted):
**3/3** — example 1,211 ms, hackernews 1,046 ms, wikipedia
goto 4,625 ms, body 109,512 chars, textContent 146,727 chars.
One cosmetic note on the proof run: the `title` step read `""`
for Wikipedia while reporting `ok: true`; the CDP modern probe
in the same session read "Internet - Wikipedia" correctly, so
this is a probe read race, not an engine issue.

### §7.3 The `note_inline_attribute` deviation is correct — and the plan was wrong

The builder's §4.1 deviation is a real plan error, owned here:
the plan's §2.2 ("the IDL setter keeps `last_attribute`
untouched") is necessary but not sufficient. On a
parse-then-IDL-set sequence the first sync sees `attr != last`
(`last` is still `None` — sync never ran) and wrongly lets the
attribute win over the IDL handler, which was the most recent
writer. The builder's fix — the setter records the current
attribute as the sync baseline WITHOUT compiling (a shadowed
body must not record a syntax error) — makes
"most recent writer wins" hold exactly, and the parent's own
Gate 1 re-runs exercise it (cases 5a–5e: IDL override, `null`
not reactivating, later `setAttribute` re-activating). The
parent read the code (`events.rs:245–410`, `bindings.rs:7323–7420`):
`compile_inline_handler` evals `(function(event){\n<body>\n})`
with filename `"<inline-handler>"` and stores the function in
`__veyra_refs`; `sync_inline_handler` runs at the top of
`run_phase` before the listeners snapshot, compares attribute
vs `last_attribute`, removes the live `on*` entry of either
kind on change, compiles + pushes a bubble-phase
`ListenerEntry`, and records a failed source as
`last_attribute` so a syntax error surfaces exactly once via
`errors_staging`. `remove_live_on_handler` removes both kinds
defensively, deletes the `__cb_` refs, and keeps
`last_attribute`. The getter syncs first (compile-on-read)
and prefers IDL, then inline, else `null`. All borrows are
taken in explicit scopes — the §4.2 RefCell trap is genuinely
fixed, not worked around: the `if let` scrutinee temporary
that bit `remove_live_on_handler` is gone (hoisted plain `let`).

### §7.4 TND is 68/47, not 73/47 — a stale tally carried since at least M103

The builder's report and §2 table say TND "73 passed, 47
failed (exact baseline)". The logs say otherwise: the parent's
TND log sums to **68 passed / 47 failed** (44 ok-lines, 5
failed-lines), and the builder's own TND log has the IDENTICAL
per-binary vector (verified line by line — same 44 ok counts in
the same order). The M103, M104, and M105 parent TND logs sum
to 68/47 by the same counting method. So the correct statement
is: **TND is 68 passed / 47 failed, unchanged since M103** —
zero drift from this milestone, and the "73" is a tally error
of +5 carried in the eval docs (and the cross-check arithmetic)
since at least M103. It changes no verdict: the failing set is
the same 47 pre-existing js-dependent failures, and the
cross-checks computed with 73 (M105: 4546, M106 builder: 4572)
should read 4541 and 4567/4568 respectively. This §7 is the
correction on the record; the wrap-up records the corrected
cross-check.

### §7.5 Parent probe — the §5 uncovered case now has evidence

The builder's §5 notes that `removeAttribute('onclick')` after
an IDL set clears the IDL handler too (one-slot model), "not
covered by a gate case". The parent probed it directly over
BiDi (`parent-inline-removeattr-probe.mjs`, deleted after the
run; log in `m106-logs-v/`): (1) attribute handler fires;
(2) IDL override wins; (3) `removeAttribute` after the IDL set
→ nothing fires (slot null); (4) a later `setAttribute`
re-activates the attribute handler. **4/4 PASS.** The §5
item is now evidence-backed, not just spec-argued. The
builder's other §5 items stand: Tier 2 scope chain (Boa `with`
proven feasible by the §3 probe — not built), `<body>`/`onload`
→ window handlers, `javascript:` URLs, and the gate-fixture
layout quirk (§4.4: a button's flow height is its line-height
19.2px, not its 40px border-box height — pre-existing, out of
scope, fixture works around it with `display:block`).

### §7.6 What M106 closes

Before M106, a parsed `onclick="..."` never fired — the M103
gate found it, and the M105 `waitForSelector` gap was the other
half of that gate's two findings. M106 closes the first half:
inline handlers now compile lazily at dispatch, with the
one-slot IDL/attribute precedence exactly enforced, syntax
errors surfaced once via the M96 path, unknown `on*` names
never compiled, and SVG elements covered through the same
attribute-generic path. Suite 113 → **115**. The remaining
half of the M103 finding — the BiDi isolated-realm lifecycle
gap (M105 §7.3) — is untouched by this milestone and still
needs its own `script.createRealm` milestone.
