# M119 Plan — `window.onload` / `body.onload` unification

## §0. Summary

**Problem (M110 §2.3.2 / §3.4, named deviation, still open):**
the spec has ONE shared `load` handler, Veyra has two slots.
`window.onload` lives in `window_listeners` (M101); the
`<body>` element's `onload` lives in `node_on_handlers`
(M106/M101). `dispatch_load` runs BOTH: the window dispatch
(`dispatch_event_at_window`) fires `window.onload`, then the
body-onload bridge fires the body's live `on*` entry for
`"load"`. When both are set, both fire — the spec says only
one fires (last write wins). A sandbox `window.onload` is a
third slot under M111's per-realm model: `dispatch_load` runs
only in the main runtime, so a sandbox realm's window `load`
listeners never fire at all (unprobed — verify in §2).

**Fix:** unify the slots. Setting `body.onload` (IDL or
content attribute) writes the WINDOW's `load` handler slot;
reading `body.onload` reads the window's slot; setting
`window.onload` writes the same slot. On `load`, exactly one
handler fires. The body bridge in `dispatch_load` must NOT
run a separate handler afterwards. The body's
`addEventListener("load")` listeners still must NOT fire
(the event targets the window and does not bubble — M110
contract, keep it).

Eval doc to write: `docs/ONLOAD_UNIFICATION_EVALUATION.md`
(§§0–6 yours; §7 is the parent's).

## §1. Parent audit (verified from the code, 2026-11-22)

- `BoaRuntime::dispatch_load` (`crates/veyra-js/src/runtime.rs:3396`):
  window dispatch via `dispatch_event_at_window`
  (`events.rs:218`) — runs window listeners INCLUDING
  `window.onload` (entries in `window_listeners`,
  `runtime.rs:1255`, at most one on* per type, M101) —
  then the body bridge (~:3420): `sync_inline_handler`
  + the body's live `on*` entry for `"load"` (attribute or
  IDL, IDL wins when live) with `this` = the body wrapper.
  The named deviation is in the doc comment itself
  (§3.4): "when both `window.onload` and `body.onload` are
  set, both fire — the spec has ONE shared handler;
  unifying the slots is a follow-up."
- Element `on*` IDL install: `bindings.rs` ~7420–7565 —
  `node_on_handlers` keyed by (node ptr, type); the getter
  syncs the live inline refs. Window `on*` install:
  `bindings.rs` ~7351–7381 — `window_listeners` vec per
  type, retains the vec, deletes the ref on null.
- `dispatch_load` is called on the MAIN runtime only
  (`lib.rs:3868`). No sandbox runtime ever runs a load
  dispatch. The M113 deferred window drain
  (`dispatch_event_at_window_for_drain`, `runtime.rs:3144`)
  exists and is the mechanism a sandbox load delivery
  would reuse — it replays a full window walk in main;
  check whether it can be driven per sandbox runtime
  instead (the drain is per-runtime: each runtime has its
  own `window_listeners`).
- Spec to verify (WHATWG HTML, living standard): the
  `onload` event-handler IDL attribute on `Window`
  (WindowEventHandlers) and on `HTMLBodyElement` — the
  body/frameset `onload` content attribute and IDL
  attribute are the WINDOW's handler, not the body's own.
  Verify from the live spec which body attributes map to
  the window (at minimum `load`; the WindowEventHandlers
  set may cover more — e.g. `onerror`, `onhashchange` —
  record the full table in the eval §2, unify `load` now,
  and name the rest as follow-up unless the mechanism
  generalizes trivially).

## §2. Probe first (mandatory — before the fix)

1. **Double-fire (engine test or BiDi gate):** set BOTH
   `window.onload = f` and `<body onload="g()">` (and the
   reverse order, and the IDL `body.onload = h` form);
   navigate / fire load; count firings. Expected today:
   both fire (the bug). After the fix: exactly one fires,
   the LAST one set — in both orders.
2. **Read-back:** after setting `body.onload = f`,
   `window.onload === f` must be true (same slot); after
   setting `window.onload = g`, `body.onload === g` must
   be true. Setting one to `null` clears the other.
3. **Sandbox silence (probe, BiDi gate with a raw-WS
   sandbox evaluate):** a sandbox realm's `window.onload`
   / `window.addEventListener("load")` — does it fire on
   navigation today? Expected: never (dispatch_load is
   main-only). Record the result honestly; the fix must
   make sandbox window load listeners fire (deferred, via
   the M112/M113 drain shape — the load event is
   engine-driven, so the engine must queue the deferred
   dispatch for each sandbox runtime after the main load
   dispatch, the same way sandbox dispatches drain after
   a JS entry point).
4. **Controls (must stay green):** body's
   `addEventListener("load")` does NOT fire on window
   load; `document.onreadystatechange` untouched; the
   M110 gate (7/7 both drivers) stays green.

## §3. What to build

- One shared `load` handler slot for window + body:
  the body's `onload` IDL getter/setter and content
  attribute compile target the window slot
  (`window_listeners["load"]`); the body's
  `node_on_handlers` must no longer hold a separate
  `"load"` entry for the body element. Deleting the
  body's inline `onload` attribute clears the window
  slot (verify — the spec rule for content-attribute
  removal; record what the code does).
- `dispatch_load`: remove the separate body-bridge
  invocation of the body's handler (the window dispatch
  already runs the one shared handler). Keep the
  `this` = body wrapper behavior ONLY if the spec says
  the shared handler's `this` is the body when set via
  body — check the spec: the `onload` handler on Window
  runs with `this` = the Window; the body's attribute
  compiles to a handler whose `this` is... verify and
  record. Do NOT guess.
- Sandbox load delivery (§2.3): after the main load
  dispatch, queue the deferred window-load dispatch for
  each live sandbox runtime (drain after the main
  dispatch returns, same shape as the M112/M113 drain).
  A sandbox `window.onload` set AFTER load must not
  retro-fire.
- If the spec check in §1 shows the body↔window mapping
  covers more than `load` and the mechanism is the same
  slot-sharing, unify those too; otherwise name them in
  §6. Do NOT silently widen scope without the spec table.

## §4. Gates (§5 of the eval)

- BiDi gate (Puppeteer + raw-WS sandbox part):
  double-fire both orders, read-back both directions,
  null-clears-both, sandbox load fires once, control
  (body `addEventListener("load")` silent). Kept as a
  permanent regression (regressions 133 → 134).
- Engine tests: shared-slot read-back + last-wins +
  sandbox load delivery (unit-level, where the engine
  exposes it).
- M110 gate (7/7 both drivers) must stay green —
  re-run it as part of verification, not just the
  regression glob.

## §5. Verification tallies (expected)

- Builds debug + release: exit 0; warnings = the same 3
  pre-existing (`bindings.rs:884/905`, `observer.rs:215`).
- Battery: default **1546**, realtext **1566**, nodefault
  **1546**, stub **52** (plus exactly the new engine-test
  delta, if any), TND **73/47**, fuzz **2000/2000**, M11 ✓✓,
  cross-check **4783/47** + the same delta.
- Regressions **133 → 134** (the new gate), raw **12/12**,
  Gate 3 **23/23**, probes **11/11** both drivers, old probe
  **3/3** as-run.
- Suite: regressions 133 → 134.

## §6. Follow-ups (named, not authorized)

- The rest of the WindowEventHandlers body↔window table
  (if §1 shows more than `load` and the mechanism did not
  generalize).
- `frameset.onload` (same rule, no frameset support today).
- Worker realms, sync delivery, combined CDP+BiDi server
  (the rest of the chain).

## §7. [PARENT — to be written by the parent agent]

## §8. Logs

- Builder logs: `~/workspace/m119-logs/` — NEVER in
  `m119-logs-v/`.
- Parent logs: `~/workspace/m119-logs-v/`.
- Copy ALL suite drivers from `~/workspace/m118-logs-v/` and
  update the hardcoded `L=` in EVERY one to
  `~/workspace/m119-logs` (builder) / `~/workspace/m119-logs-v`
  (parent) FIRST, then diff all of them against the previous
  milestone's before the first run.
- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates. Run suites
  SEQUENTIALLY; never start a second full cargo run beside a
  live one. All workspace battery runs use `--no-fail-fast`.
