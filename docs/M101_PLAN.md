# M101 — GlobalEventHandlers (`on*` IDL attributes) (Phase 5, modern websites)

El gassed M101 2026-11-20 07:32 WIB ("Gas aja" — the pick is the
parent's: GlobalEventHandlers first, `hashchange` next as M102).
Reason for the order: `on*` is the prerequisite — even
`window.onhashchange = ...` needs it — and it moves React (and
every framework) off legacy fallback paths; `hashchange` alone
only helps apps that already listen for it via `addEventListener`.
M100 §4 named this as the proper fix for the `attachEvent`
fallback: `"oninput" in document` is false today, so React 19
takes its IE path on every focusin.

## §0. What is known (parent audit, 2026-11-20)

- Veyra defines exactly ONE `on*` accessor: `window.onpopstate`
  (bindings.rs:7869-7917, M57). Its pattern is the template for
  the whole family. The getter reads `window_on_handlers`
  (runtime.rs:1019 — `HashMap<String, u64>`, "Only `onpopstate`
  exists today; the map is generic for future handlers") and
  returns the function from `__veyra_refs` or `null`. The setter
  removes the old handler FIRST (retains the `window_listeners`
  vec, deletes the ref), then — only if the new value is a
  function — stores it, pushes a `ListenerEntry` (bubble, not
  once, not passive) into `window_listeners`, and records the
  ref id. `null` / non-function clears, no throw. Comment:
  "addEventListener listeners and this handler both fire
  (registration order: the handler sits where it was last
  assigned)."
- Node listeners live in `HostState::listeners`
  (`HashMap<(usize, String), Vec<ListenerEntry>>`, runtime.rs:924,
  keyed by (node pointer, event type)); window listeners in
  `window_listeners` (runtime.rs:928, keyed by type alone).
  Dispatch needs NO changes: `dispatch_event_at_window`
  (events.rs:187) runs `window_listeners`; the node unified
  walk runs `listeners`. A setter that stores a `ListenerEntry`
  in the same maps makes the handler fire through the existing
  path.
- `Document` inherits through the node-proto chain (M100 §1:
  `attachEvent` on the node proto reaches Document). The node
  proto is therefore the one install point for Document +
  Element; the global object needs its own install (window).
- `history_js.rs` has the `onpopstate` engine tests (assignment
  fires after `addEventListener`, etc.) — the pattern for M101's
  engine tests. `puppeteer-test-window-events.mjs` is in the
  regression suite.
- The M100 eval (§0 Amendment 2) records: React 19's
  input-value tracking falls back to the IE path when
  `"oninput" in document` is false.

## §1. Design (pinned — do not re-litigate in the build)

Generalize the proven `onpopstate` pattern, table-driven, one
install loop. No dispatch changes.

1. **Name table.** The WHATWG HTML Standard
   `GlobalEventHandlers` + `WindowEventHandlers` lists, as a
   static table in code. The eval doc must cite the source, list
   the count, and name any deliberate exclusion. `window.onerror`
   gets the PLAIN `EventHandler` treatment (store + fire as a
   listener with the event object) — no `ErrorEvent` semantics,
   no return-value suppression; recorded deviation, not faked.
2. **Window.** Reuse `window_on_handlers` (already generic) +
   `window_listeners`. Install one accessor per table name on
   the global object, with the `onpopstate` setter/getter
   semantics verbatim. `onpopstate` itself becomes one row of
   the table — its existing behavior must not change (the
   `history_js.rs` tests are the guard).
3. **Document / Element.** New `HostState::node_on_handlers:
   HashMap<(usize, String), u64>` mirroring the window map.
   Install one accessor per table name on the NODE proto
   (Document inherits through the chain; do not install
   separately on the document proto). Setter semantics exactly
   the `onpopstate` setter's, with the (node pointer, type) key.
   Getter returns the function or `null`.
4. **`in` operator.** Defining the accessors on the global
   object and the node proto makes `"oninput" in document` /
   `"onclick" in element` / `"onload" in window` true by
   construction — the gate asserts it for every table name.
5. **Firing.** The handler fires through the existing dispatch
   (it is a `ListenerEntry` in the same map, sitting where it
   was last assigned). Setting the same function twice keeps
   one handler. `removeEventListener` does NOT remove an `on*`
   handler (spec: they are separate registration paths — the
   handler is only replaced/cleared through the property).
   Verify, do not assume, and record the outcome.

## §2. Gates

- **Gate 1 — the surface works.**
  - (a) Two NEW gate scripts (CDP + BiDi) in the suite glob:
    a GlobalEventHandlers surface script. For EVERY table name:
    `"onX" in window` / `in document` / `in element` is true;
    getter is `null` initially; setter stores and the getter
    returns the SAME function; setter `null` / non-function
    clears (no throw); re-assignment replaces (prove the OLD
    handler no longer fires). Firing proven live: element
    `onclick` fires on a driver click; `oninput` fires on a
    JS-dispatched `input` event; window `onpopstate` still
    fires on traversal (already covered by history_js — the
    script asserts it once through the driver too).
  - (b) React modern-path proof: EDIT the two existing mount
    scripts (`cdp-react-mount.mjs`,
    `puppeteer-react-mount-bidi.mjs`) to wrap
    `Element.prototype.attachEvent` with a counter BEFORE the
    bundle loads and assert ZERO calls after mount + focusin
    into the autoFocused input. This proves React took the
    modern input-tracking path. The mount assertions stay
    unchanged.
  - (c) Engine tests: new `crates/veyra-engine-api/tests/
    event_handlers.rs` — window set/get/clear/replace/fire,
    node set/get/clear/replace/fire, `in` truth on all three
    targets, `removeEventListener` does not remove an `on*`
    handler, `window.onerror` plain treatment (stores, fires,
    no suppression semantics).
  - (d) No-change audit: the `history_js.rs` `onpopstate`
    tests still pass unmodified; the `attachEvent` tests
    still pass (the method still exists and still registers —
    React just stops calling it).
- **Gate 2 — battery.** Suite grows by the new tests (count
  them in the report). TND failure-set diff vs M100 must be
  EMPTY. Fuzz 2000/2000, M11 ✓✓, cross-check = M100 + 3×(new
  tests). No other tally moves except the named additions.
- **Gate 3 — regressions unchanged except the suite growth.**
  Regressions 104/104 (102 + 2 new scripts; only the known
  Wikipedia flake may fail, proof as usual), raw 9/9, Gate 3
  23/23, probes 11/11 both drivers, old probe 3/3.

## §3. Non-goals

- No `hashchange` dispatch (M102 candidate — explicitly next,
  not this milestone). No Location setters. No `ErrorEvent`
  semantics for `window.onerror`. No dispatch-order changes.
- No changes to the `onpopstate` behavior itself (it becomes
  one table row; the existing tests guard it).
- No changes to gate scripts other than the two new ones and
  the two mount-script counter additions, no changes to any doc
  except the M101 eval doc.

## §4. Deliverables

- Eval doc `docs/GLOBAL_EVENT_HANDLERS_EVALUATION.md` §§0–6
  (builder): §0 what shipped (with the name-table source +
  count + any exclusion), §1 code map, §2 gates (with the
  (a)–(d) results), §3 the React modern-path proof (the
  counter reading), §4 open items, §5 log index. Parent
  writes §7.
- Logs in `~/workspace/m101-logs/` (builder) and
  `~/workspace/m101-logs-v/` (parent verification). Drivers
  copied from `~/workspace/m100-logs/`, `L=` updated in ALL
  four, diff-verified to differ only in `L=`.
