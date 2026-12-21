# GlobalEventHandlers — Evaluation (M101)

## §0. What shipped

M101 installs the `on*` IDL attribute family, table-driven from
the proven `window.onpopstate` pattern (M57). `window`,
`Document`, and `Element` all expose one accessor per table
name: the getter returns the stored function or `null`; the
setter replaces the old handler (at most one live per target +
type) and registers it as a `ListenerEntry` in the same maps
`addEventListener` uses, so the handler fires through the
existing dispatch with no dispatch changes. `"oninput" in
document` is now true — React 19 takes its modern
input-tracking path (the M100 §4 proper fix), proven by the
mount-gate counter: `Element.prototype.attachEvent` is never
called, on either driver, after mount + focusin.

**Name table — source, count, exclusions.** The table is the
WHATWG HTML Standard §8.1.8.2.1 `GlobalEventHandlers` +
`WindowEventHandlers` mixins, fetched live 2026-11-20:
**94 names** (76 + 18), event names without the `on` prefix,
in `EVENT_HANDLER_NAMES` (bindings.rs). Deliberate
exclusions: `mousewheel` (removed from the standard; `wheel`
is the modern name) and `visibilitychange` (a `Document`-only
handler from the Page Visibility spec, in neither mixin).
`onerror` (`OnErrorEventHandler`) and `onbeforeunload`
(`OnBeforeUnloadEventHandler`) get the plain `EventHandler`
treatment per the plan — store + fire as a listener, no
`ErrorEvent` semantics, no return-value suppression.
Deviation, per the plan's gate (a): the `WindowEventHandlers`
names (window-only in the spec: `popstate`, `hashchange`,
`message`, …) are installed on Document/Element too, because
the gate asserts `"onX" in document` / `in element` for
every table name.

### Deviations from the plan (§1 design)

None in the engine design. Two test-only corrections, both
script bugs, no engine change:

- **Step 5a bubble (both new gate scripts).** The first run
  failed at `5a onclick fires on driver click` with log
  `"click,b"`: step 4 had left `window.onclick` set, and a
  button click bubbles all the way to the window, so the
  window handler appended to the same log. Correct engine
  behavior; the script now clears `window.onclick` in the
  5a setup. Both scripts green after the fix.
- **BiDi mount counter mechanism.** `page.evaluateOnNewDocument`
  does NOT work over BiDi: Puppeteer maps it to
  `script.addPreloadScript` WITH a `contexts` argument, and
  Veyra rejects it — `unsupported operation preload scripts
  are global in Veyra (no per-context scoping)` (the M96
  §2.8 gap, now with a fresh concrete symptom). The BiDi
  mount script installs the same counter wrap via an inline
  `<script>` in the fixture shell before the bundle tag
  instead; the counter assertions are unchanged. The CDP
  mount script keeps `page.addInitScript` (which works).
  No engine change — fixing `addPreloadScript` scoping is a
  protocol milestone of its own, recorded in §4.

One implementation finding, plan §1.5 ("verify, do not
assume"): a naive port of the `onpopstate` setter WOULD
have let `removeEventListener` remove an `on*` handler —
both `removeEventListener` implementations match by callback
object identity against every entry in the vec, including
`on*` entries. The implementation therefore skips entries
whose ref id is a live `on*` handler (exactly the values of
`window_on_handlers` / `node_on_handlers`) in both
`removeEventListener` implementations — and, for
consistency, in `detachEvent` too (the `attachEvent`
counterpart must not remove an `on*` handler either). The
engine test proves the behavior on both targets.

## §1. Code map

| Area | File | What changed |
| --- | --- | --- |
| Name table | `crates/veyra-js/src/bindings.rs` (`EVENT_HANDLER_NAMES`) | 94 names (76 Global + 18 Window), cited source + exclusions + the window-only-names-on-nodes deviation in the comment |
| Window install | `crates/veyra-js/src/bindings.rs` (`install_window_event_handlers`) | One accessor per table name on the global object; `onpopstate` is one row of the table — the old hand-written block is deleted, behavior unchanged (guarded by `history_js.rs`) |
| Node install | `crates/veyra-js/src/bindings.rs` (`install_node_event_handlers`, called at the end of `build_node_proto`) | One accessor per table name on the node proto (Document inherits through the chain; nothing installed separately on the document proto); (node pointer, type) key |
| Node map | `crates/veyra-js/src/runtime.rs` (`HostState::node_on_handlers`) | New `HashMap<(usize, String), u64>` mirroring `window_on_handlers`, + init in `HostState::new` |
| Removal guard | `crates/veyra-js/src/bindings.rs` (node + window `removeEventListener`, node `detachEvent`) | Skip entries whose ref id is a live `on*` handler (values of the on-handlers maps) |
| Mount gates | `crates/veyra-devtools/tests/client/cdp-react-mount.mjs`, `crates/veyra-bidi/tests/client/puppeteer-react-mount-bidi.mjs` | `attachEvent` counter wrap before the bundle loads (CDP: `addInitScript`; BiDi: inline shell script — see §0) + zero-calls assertion after mount + blur/focus |

### Engine tests (new)

- `crates/veyra-engine-api/tests/event_handlers.rs` (6 tests):
  `window_set_get_clear_replace_and_fire`,
  `node_set_get_clear_replace_and_fire` (element + document),
  `in_operator_all_names_all_targets` (all 94 names × 3
  targets, with a count assertion pinning the table size),
  `remove_event_listener_does_not_remove_on_handler`
  (node + window), `same_function_twice_fires_once`,
  `window_onerror_plain_treatment`.

### Gate scripts (new, 2 total → suite 102 → 104)

- CDP (`crates/veyra-devtools/tests/client/`):
  `cdp-event-handlers.mjs`.
- BiDi (`crates/veyra-bidi/tests/client/`):
  `puppeteer-event-handlers-bidi.mjs`.
- The two mount scripts carry the M101 counter additions
  (no new files).

## §2. Gates

### (a) New gate scripts — 2/2 green (both drivers)

| Script | Result |
| --- | --- |
| `cdp-event-handlers.mjs` | PASS (`gate1-cdp-event-handlers.log`) — 94-name `in` sweep + initial-null sweep clean, same-function store, null/non-function clear, re-assignment replaces, driver click fires `onclick`, dispatched `input` fires `oninput`, `onpopstate` fires on traversal |
| `puppeteer-event-handlers-bidi.mjs` | PASS (`gate1-puppeteer-event-handlers-bidi.log`) — same |

### (b) React modern-path proof — green, both drivers

| Script | Result |
| --- | --- |
| `cdp-react-mount.mjs` (edited) | PASS (`gate1-cdp-react-mount.log`) — mount assertions unchanged (h1 "todos", lanes clear, zero errors) + `attachEvent wrap installed` + `attachEvent never called (React modern path)` |
| `puppeteer-react-mount-bidi.mjs` (edited) | PASS (`gate1-puppeteer-react-mount-bidi.log`) — same |

### (c) Engine tests — 6 new, all pass

`event_handlers` 6/6 on the first run (no failures to
iterate on).

### (d) No-change audit

- `history_js.rs` `onpopstate` tests still pass unmodified
  (covered by the battery default phase, 1445/0 — the file
  is unchanged).
- `attach_event.rs` tests still pass unmodified (same
  battery run); the method still exists and still registers
  — React just stops calling it (proven by (b)).

### Gate 2 — battery — GREEN (one run, fixed tree)

- default **1445** passed, 0 failed (M100 1439 + 6)
- realtext **1465** passed, 0 failed (M100 1459 + 6)
- nodefault **1445** passed, 0 failed (M100 1439 + 6)
- stub **52** passed (M100 52)
- true-nodefault **73** passed / **47** failed — TND
  failure-set diff vs M100: EMPTY (47 = 47, identical names)
- fuzz **2000/2000**, 0 panics, slowest 14,084 µs (#0)
- M11 style + geometry hashes unchanged ✓✓
- cross-check **4480/47** = M100 4462 + 3×6 ✓

No tally moves except the 6 named new tests. (The default
phase took ~10 min in the `test262_modules` binary; the
whole battery took ~31 min — VM slowness, not a regression.)

### Gate 3 — regressions / raw / Gate 3 / probes — GREEN

- regressions **104/104** (suite 102 → 104; the known
  Wikipedia flake did NOT fail the script this run, so no
  proof run was needed)
- raw **9/9** (`raw.log`)
- Gate 3 **23/23** (`gate3.log`)
- probes **11/11 both drivers** (CDP `probe-cdp.log`,
  BiDi `probe-bidi.log`: 11 sites, 11 `load` ok, 11
  `firstFailure: null`)
- old probe **3/3** (`probe-old.log`): WS opened, first
  message is Playwright `initialize` (not `session.new`),
  `firefox.connect` times out — the M22 negative result
  holds. (First attempt failed only because the probe
  script lives in the BiDi client dir, not the devtools
  one — wrong path in the run command, re-ran from the
  right dir.)

## §3. React modern-path proof

The counter reading, both drivers, after mount + a forced
post-mount focusin (blur, then driver focus on the
autoFocused `.new-todo` input):

- `attachEvent wrap installed`: `true` (the wrap itself
  installed — the zero below is not vacuous).
- `attachEvent never called (React modern path)`:
  `window.__attachEventCalls === 0`.

Before M101, the same mount failed the gate on one
deterministic page error (`TypeError: not a callable
function` at bundle:2:187555, React 19's IE fallback
calling the then-missing `attachEvent` on focusin). With
`"oninput" in document` now true, React takes the modern
input-tracking path and never touches `attachEvent` — the
mount gate's zero-error assertion and the counter agree.
The mount assertions themselves are unchanged (h1 "todos",
lanes clear, zero driver-visible errors).

## §4. Open items

- **`script.addPreloadScript` `contexts` scoping** (M96
  §2.8, now with a fresh symptom): Puppeteer's
  `page.evaluateOnNewDocument` maps to `addPreloadScript`
  WITH `contexts`, which Veyra rejects ("preload scripts
  are global in Veyra"). A protocol milestone of its own;
  the BiDi mount script works around it with an inline
  shell script.
- `hashchange` dispatch: NOT in this milestone (M102
  candidate, explicitly next). `window.onhashchange` now
  EXISTS as an accessor (it is a table row) — setting it
  stores a handler that will fire once M102 dispatches the
  event — but no `hashchange` event is dispatched today.
- `onvisibilitychange`: not installed (Document-only,
  Page Visibility spec — a deliberate exclusion, §0).
  `onmousewheel`: not installed (removed from the
  standard — a deliberate exclusion, §0).
- `window.onerror` / `onbeforeunload`: plain `EventHandler`
  treatment (no `ErrorEvent` semantics, no return-value
  suppression) — recorded deviation, §0.
- Window-only handler names are also present on
  Document/Element (spec deviation, deliberate per the
  plan's gate, §0).
- `detachEvent` can still remove `addEventListener`
  entries by callback identity (pre-existing M100
  behavior, out of scope — only the `on*` direction was
  guarded).
- Carried: `window.self` missing; `<script src>`
  onload/onerror never fire; `setImmediate` presumably
  absent (unverified); `URL.href`/`toString` omit the
  fragment (M100 §4); fragment-only anchor clicks update
  the current entry instead of pushing (M100 §4); no JS
  `DOMContentLoaded` / `load` events dispatched to the
  page (M80).

## §5. Log index

All logs in `~/workspace/m101-logs/` (drivers copied from
`~/workspace/m100-logs/`, `L=` updated in ALL four,
diff-verified to differ only in `L=`):

- `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
  `run-gate3.sh` (suite drivers)
- `gate1-cdp-event-handlers.log`,
  `gate1-puppeteer-event-handlers-bidi.log`,
  `gate1-cdp-react-mount.log`,
  `gate1-puppeteer-react-mount-bidi.log`
- `battery.log`, `battery-progress.txt`, `battery-*.log`
  (Gate 2; see §2)
- `regressions.log`, `raw.log`, `gate3.log`, probe logs
  (Gate 3; see §2)

## §6. (placeholder — parent §7 follows)

## §7. Parent verification (parent only)

### 7.1 What the parent checked independently

- **Name table verified against the live WHATWG standard.**
  The parent opened the HTML Standard §8.1.8.2.1 (crawled
  2026-11-20 01:37 UTC) and compared every name: Global 76 +
  Window 18 = **94, exact** — including `command`,
  `copy`/`cut`/`paste`, `beforematch`, `scrollend`,
  `pagereveal`/`pageswap`, and the `webkit*` names (all four
  are in the current standard, as the builder claimed).
  `mousewheel` is correctly absent. The builder's "verified
  against live WHATWG text" claim holds.
- **Own live probe — the surface.** `m101-logs-v/
  parent-event-handlers-verify.mjs` (CDP, debug binary,
  plain fixture, 13 assertions, all correct): `"oninput" in
  document`, `"onhashchange" in window`, `"onclick" in
  element` all true; `"onmousewheel" in document` false
  (excluded); getter `null` initially; setter stores and the
  getter returns the SAME function; `onclick` fires on a
  dispatched click; re-assignment replaces (old handler
  never fires); `removeEventListener` does NOT remove the
  `on*` handler; `null` / non-function clears without
  throwing; window `onclick` and document `oninput` fire on
  dispatched events.
- **Mount scripts re-run by the parent.** Both edited mount
  scripts on the final binary: CDP `ALL OK` and BiDi `ALL
  OK`, each with `attachEvent wrap installed` AND
  `attachEvent never called (React modern path)`. The
  modern-path proof is confirmed by the parent's own run.
- **Event-handlers script re-run by the parent.** CDP
  `cdp-event-handlers.mjs`: `ALL OK`.
- **New engine tests re-run by the parent.** `cargo test -p
  veyra-engine-api --test event_handlers`: 6/6.
- **Gates tallied from the builder's saved logs.** Battery:
  default 1445/0, realtext 1465/0, no-default 1445/0, stub
  52/0, true-nodefault 73/47, fuzz 2000/2000 (slowest
  14,084 µs), M11 ✓✓ — exactly M100 + 6 in each js phase.
  TND failure-set diff vs M100 verified by the parent
  (failure-name sets, 47 vs 47, diff EMPTY). Cross-check
  4480/47 verified by arithmetic (1445+1465+1445+52+73 =
  4480). Regressions 104/104 (the Wikipedia flake did not
  fail the script this run), raw 9/9, Gate 3 23/23, probes
  11/11 both drivers. Drivers: all four differ from m100 by
  exactly 2 lines (the `L=` lines).
- **Code reads.** The name table (`EVENT_HANDLER_NAMES`,
  bindings.rs:7213) with its source comment; the window
  install (table loop, `onpopstate` now one row — the old
  hand-written block deleted); the node install on the node
  proto; the `node_on_handlers` map (runtime.rs); the
  removal guard in all three places (node
  `removeEventListener` :1530, node `detachEvent` :1657,
  window `removeEventListener` :8020 — each skips entries
  whose ref id is a live `on*` handler). The BiDi mount
  script's counter wrap lives in an inline `<script>` in
  the fixture shell BEFORE the bundle tag (verified in the
  script) — the wrap is installed, so the zero is not
  vacuous.

### 7.2 Adjudication of the deviations

- **Step 5a bubble fix (test-only).** The first run failed
  because a button click bubbles to the window and the
  window handler (left set from step 4) appended to the
  same log. Correct engine behavior; the script clears
  `window.onclick` in the setup. Accepted.
- **BiDi mount counter mechanism (test-only).** Puppeteer's
  `evaluateOnNewDocument` maps to `script.addPreloadScript`
  WITH `contexts`, which Veyra rejects (the M96 §2.8 gap).
  The BiDi script works around it with the inline shell
  script; the CDP script keeps `addInitScript`. No engine
  change. Accepted; the gap now has a fresh concrete
  symptom in §4, and fixing `addPreloadScript` scoping is
  its own protocol milestone.
- **The §1.5 finding — `removeEventListener` guard.** The
  plan said "verify, do not assume": the builder verified
  the naive port WOULD have let `removeEventListener`
  remove an `on*` handler (both implementations match by
  callback identity against every entry, including `on*`
  entries) and implemented the guard in both
  `removeEventListener` implementations and in `detachEvent`
  (verified in code, §7.1, + engine test). This is the
  spec-correct behavior the plan required. Accepted as an
  in-milestone implementation finding.
- **Window-only names on Document/Element.** This deviation
  was FORCED by the plan's own gate (a), which required
  `"onX" in document` / `in element` for every table name.
  The eval records it honestly as deliberate. Accepted —
  but the plan, not the builder, owns the deviation.

### 7.3 Correction on the record — the eval's exclusion list is incomplete

Eval §0 names two deliberate exclusions: `mousewheel` and
`visibilitychange`. There are three: `onreadystatechange`
is also Document-only (same §8.1.8.2 list as
`visibilitychange`, confirmed in the live standard text the
parent read) and is also absent from the table. The code is
correct — the table is the two mixins, nothing else — but
the exclusion list in the eval doc should have named all
three. Corrected here.

### 7.4 Verdict: M101 DONE

The `on*` family is installed on window, Document, and
Element with the proven `onpopstate` semantics, the table
matches the live standard exactly, and React 19 provably
takes its modern input-tracking path on both drivers
(`attachEvent` never called). The M100 §4 proper fix is
landed.
