# M106 — Inline event-handler content attributes (`onclick="..."` etc.) are wired

## §0. Context

M103 found it and parent-confirmed it by own probe: Veyra
never wires inline handler attributes — a fixture had to use
`addEventListener` instead of `onclick="..."`. El gassed
both halves ("Gas keduanya", 2026-11-20 23:59): M105 first,
this milestone second.

Parent audit (2026-11-21, code reads only, no build yet):

- There is NO `onclick` handling anywhere in the engine
  (grep: zero hits outside tests). The M101 `on*` IDL
  accessors (`bindings.rs:7221`, `EVENT_HANDLER_NAMES` = 94
  names) are the only `on*` machinery.
- Attributes live in `veyra-dom` (`NodeRef::set_attribute`,
  `node.rs:166` — names lower-cased on set, so `ONCLICK` /
  `onClick` both land as `onclick`). The parser already puts
  them in the DOM (`tree_builder.rs:870`); `setAttribute` /
  `removeAttribute` go through the same DOM store. The DOM
  layer has no JS access, so compilation CANNOT happen at
  parse time — it must happen in the JS layer (`veyra-js`),
  where Boa lives.
- Dispatch is ONE walk (`events.rs:64` `dispatch_event_at_node`
  → `run_propagation_walk` → `run_phase` per node in the path:
  capture / target / bubble). `run_phase` (`events.rs:234`)
  snapshots `HostState::listeners[(ptr, event_type)]` and calls
  each entry with `this` = the wrapped node and the event
  object (`call_stored_callback`). The M101 IDL setter pushes
  its entry into that SAME `listeners` map and records the
  ref id in `node_on_handlers` (`runtime.rs:1036`) — dispatch
  never reads `node_on_handlers` directly.
- There is NO function-from-source helper and NO string
  `setTimeout` in `veyra-js` — compiling a handler body is a
  NEW capability. Boa 0.22 is the compiler: evaluate
  `(function(event){ <body> })` and store the function in
  `__veyra_refs` (reuse `store_in_refs` / `next_ref_id`).
- The hook point is `run_phase`, before the snapshot: one
  call per node per phase covers the target AND every
  ancestor (capture + bubble) with zero parser changes and
  zero `setAttribute` changes — the sync reads the CURRENT
  DOM attribute, so parser-set, `setAttribute`-set, and
  `removeAttribute`-cleared attributes are all handled by the
  same code.

Baselines (M105, parent verification in flight — confirm the
final M105 tallies from `docs/AWAIT_PROMISE_WAIT_EVALUATION.md`
§7 before spawning): battery 1467/1487/1467/52, TND 73/47,
fuzz 2000/2000, cross-check 4546/47; regressions 113/113,
raw 9/9, Gate 3 23/23, probes 11/11 both, old probe 3/3.
BiDi methods 38. Pin: puppeteer-core 25.18.1,
playwright-core 1.65.0.

## §1. Goal

After M106, for every `on*` content attribute (`onclick`,
`oninput`, `onchange`, … — all 94 `EVENT_HANDLER_NAMES`):

1. `<button onclick="window.__x = 1">` + a real click fires
   the handler (`__x === 1`); `this` inside the handler is
   the button; the `event` argument is the click event
   (`event.type === 'click'`, `event.target` is the button).
2. The handler fires on bubbled clicks too: a child click
   runs the PARENT's `onclick` during the bubble phase (and
   an ancestor's `onclick` during capture is NOT a thing —
   inline handlers are bubble-phase, like the IDL ones).
3. `el.setAttribute('onclick', '...')` after load wires the
   handler for the next click; `el.removeAttribute('onclick')`
   unwires it (next click does nothing).
4. `el.onclick` (the M101 IDL getter) returns the compiled
   function when only the attribute is set (spec:
   compile-on-read); `el.onclick = fn` overrides the
   attribute handler (only `fn` fires); `el.onclick = null`
   clears the handler AND the attribute does NOT reactivate
   (spec: one slot); a LATER `setAttribute('onclick', ...)`
   re-activates the attribute handler (most recent writer
   wins).
5. A syntax error in the body (`onclick="this is not js"`)
   never fires, never crashes, and is reported once per
   distinct source via the M96 `script_errors()` path.
6. `addEventListener('click', ...)` AND `onclick="..."` on
   the same element BOTH fire, in registration order (the
   inline handler counts as registered when first compiled
   — i.e. at the first dispatch that sees it, or at the
   first `el.onclick` read).
7. CDP and BiDi both: the same clicks work through
   Playwright (CDP) and Puppeteer (BiDi).

## §2. Design

### §2.1 Lazy compile at dispatch — the only mechanism

- New helper `sync_inline_handler(ctx, state, node, event_type)`
  called at the TOP of `run_phase` (before the listeners
  snapshot), for the node being phased. It reads
  `node.get_attribute("on{event_type}")` and reconciles it
  against per-(node, type) inline state in `HostState`
  (new map, e.g. `node_inline_handlers: HashMap<(usize,
  String), InlineHandlerState>`):
  - `InlineHandlerState = { last_attribute: Option<String>,
    ref_id: Option<u64> }` — `last_attribute` is the attribute
    value as last synced; `ref_id` is set iff the inline
    entry is currently the live `on*` entry in `listeners`.
  - Attribute value == `last_attribute` → nothing (covers
    the steady state, and the IDL-cleared case: the slot stays
    null until the attribute CHANGES).
  - Attribute changed (including present → absent) → the
    attribute is the most recent writer, so it wins: remove
    the live `on*` entry for this key (whether IDL or inline
    — shared removal helper, see §2.2), then if the new value
    is present, compile it (§2.3) and push a `ListenerEntry
    { ref_id, capture: false, once: false, passive: false }`
    into `listeners[(ptr, type)]`; record the new
    `last_attribute` + `ref_id`. If absent → record
    `last_attribute: None, ref_id: None`.
  - Compile failure → NO entry, error pushed to
    `errors_staging` (M96 pattern) ONCE per distinct source
    (the failed source IS recorded as `last_attribute`, so
    the next dispatch doesn't re-error), `ref_id: None`.
- The M101 node getter (`install_node_event_handlers`,
  `bindings.rs:7332`) calls the same sync helper first
  (compile-on-read), then returns the function from refs
  when the live entry is the inline one, else `null`. The
  window getter is untouched (`window.onclick` has no content
  attribute — §2.4).
- NO parser changes, NO `setAttribute`/`removeAttribute`
  changes, NO `tree_builder` changes. The DOM already stores
  the attribute; the JS layer reads it at dispatch time.

### §2.2 One `on*` slot per (node, type) — precedence

- The `listeners` vec for a key may hold many
  `addEventListener` entries but AT MOST ONE `on*`-family
  entry (IDL or inline). The M101 node setter already
  removes the old entry by ref id before pushing; extend it
  with a shared `remove_live_on_handler(state, key)` helper
  that removes whichever kind is live (IDL ref from
  `node_on_handlers`, inline ref from the new inline map)
  and deletes its `__cb_` ref.
- The setter's rules are UNCHANGED in shape: set-to-function
  removes the live entry and pushes the IDL one (recorded in
  `node_on_handlers`); set-to-null/non-function removes the
  live entry and records nothing — and it does NOT touch
  `last_attribute` (so a later attribute change is still
  detected by comparison, and an unchanged attribute does
  NOT reactivate — §1.4).
- `removeEventListener` must keep skipping live `on*`
  entries (M101 finding) — the shared helper must not break
  that guard; the inline entry counts as an `on*` entry for
  the guard.

### §2.3 Compilation — Tier 1 scope (explicit cut)

- `compile_inline_handler(ctx, state, body) -> Result<u64,
  JsError>`: evaluate the source
  `(function(event){ <body> })` with Boa (`Context::eval`,
  `Source::from_bytes`), store the resulting function with
  `store_in_refs` / `next_ref_id`, return the ref id. `this`
  at call time is the node wrapper and the event object is
  the single argument — both already supplied by `run_phase`
  via `call_stored_callback`, so NO new call path is needed.
- Tier 1 scope is GLOBAL scope + `this` + the `event` param.
  This covers the overwhelmingly common real-world shapes
  (`onclick="submitForm()"`, `onclick="this.classList.add('x')"`,
  `onclick="event.preventDefault()"`). The SPEC scope chain
  (element → form owner → document → global, so bare `id`
  references resolve to the element's / document's properties)
  is Tier 2, NOT this milestone: it needs either Boa
  `with`-based compilation or environment construction, and
  no helper for it exists. The builder MUST probe what Boa
  0.22 offers (`new Function` availability — test
  `new Function('event', 'return 1')` in the engine — and
  whether `with` is viable) and record the finding in the
  eval; the Tier 1 cut stands regardless.
- Return values are IGNORED (like `addEventListener`
  handlers): no `preventDefault`-on-false, no
  `beforeunload`/`onerror` special semantics (M101 already
  treats those two as plain `EventHandler`).
- A handler body that THROWS at runtime: the throw is
  recorded via the M96 `errors_staging` path (the same as a
  listener throw in `run_phase` today) and dispatch
  continues — no crash, no wedge.

### §2.4 Out of scope (named, not hidden)

- `<body onload="...">` / `<frameset on...>` mapping to
  WINDOW handlers: out of scope — Veyra dispatches NO JS
  `load`/`DOMContentLoaded` events to the page yet (M80
  follow-up), so a body `onload` could not fire even if
  compiled. It becomes possible when JS load events land;
  record the dependency.
- `javascript:` URLs — NOT this milestone (separate
  navigation semantics).
- `onerror`'s 5-arg signature / `onbeforeunload` return
  semantics — plain `EventHandler` treatment stands (M101).
- SVG/MathML elements: the mechanism is attribute-generic,
  so their `on*` attributes work through the same path —
  include one SVG assertion in the gate; do not build a
  separate path.

## §3. Gates

### §3.1 Engine tests (new file `inline_handlers.rs`, js-gated)

Follow the `await_promise_wait.rs` precedent
(`#![cfg(feature = "network")]`, tests `#[cfg(feature =
"js")]` so TND stays 47). Fixture via `TestServer` `/ok`
page + `engine.evaluate_js` / direct dispatch (follow the
`event_handlers.rs` dispatch precedent). At least:

1. Parser `onclick` fires on a dispatched click, `this`
   is the element, `event.type` is `'click'`.
2. Parent `onclick` fires on a child-targeted bubbled click;
   a second click after `removeAttribute('onclick')` does
   not fire.
3. `setAttribute('onclick', ...)` after load wires the next
   click; changing the attribute swaps the body (old body
   never runs again).
4. IDL override: `el.onclick = fn` → only `fn` fires;
   `el.onclick = null` → nothing fires (attribute present
   but shadowed); `setAttribute` again → attribute handler
   fires.
5. `el.onclick` getter returns a function for an
   attribute-only handler; `typeof el.onclick === 'function'`.
6. Syntax-error body: no fire, error recorded in
   `script_errors()`, exactly once for repeated dispatches
   with the same source; fixing the attribute makes it fire.
7. `addEventListener` + `onclick` both fire on one click.
8. `oninput` on an `<input>` fires on a dispatched `input`
   event (proves the mechanism is not click-specific).

### §3.2 Gate 1 — new scripts (BiDi + CDP, real clicks)

- `crates/veyra-bidi/tests/client/puppeteer-inline-handlers-bidi.mjs`
  (Puppeteer `page.click`): parser `onclick` button; parent
  bubble `onclick`; `setAttribute`/`removeAttribute` at
  runtime; IDL override + null + re-setAttribute;
  `onchange` on a `<select>` (real user-event path, not a
  synthetic dispatch); an SVG `rect onclick`. Count OK-lines.
- `crates/veyra-devtools/tests/client/playwright-inline-handlers.mjs`
  (Playwright `page.click`): same coverage shape over CDP,
  including the `oninput` case. Count OK-lines.

Both scripts enter the regressions glob (`playwright-*.mjs` +
`puppeteer-*.mjs`) → suite 113 → 115. Battery math: engine
tests +N → js phases +N each, cross-check +3N.

### §3.3 Gate 2 — battery + fuzz + M11 (unchanged drivers)

Copy ALL drivers from `m105-logs-v/` into `m106-logs/`,
update `L=` in EVERY one FIRST, diff all against the previous
milestone's. `--no-fail-fast` everywhere. Expect: default /
realtext / nodefault each +N, stub 52/0, TND 73/47 with an
EMPTY name-set diff vs M105, fuzz 2000/2000, M11 ✓✓,
cross-check 4546 + 3N.

### §3.4 Gate 3 — regressions + raw + gate3 + probes

Regressions 115/115 (113 + 2 new scripts; Wikipedia flake
needs the standing release-binary proof if it fails), raw 9/9,
Gate 3 23/23, probes 11/11 both, old probe 3/3.

## §4. Deviations, open questions, follow-ups (NOT this milestone)

- Spec scope chain for inline handlers (element → form
  owner → document → global) — Tier 2 (§2.3).
- `<body>` / `<frameset>` `on*` → window handlers — blocked
  on JS `load`/`DOMContentLoaded` dispatch (M80).
- `javascript:` URLs — separate milestone.
- The M105 BiDi isolated-realm gap (`waitForSelector` after
  a second navigation fails — parent-verified in M105 §7):
  the M106 BiDi gate must run its clicks on ONE page load
  per navigation pattern, or use fresh pages per case, and
  say which — do NOT let the realm gap masquerade as an
  inline-handler failure. If a gate case needs a reload, use
  a fresh `browser.newPage()` instead.
- `script.addPreloadScript` `contexts` (M96 §2.8) — still open.

## §5. Deliverables

- Code (sync helper + compile helper + M101 setter/getter
  integration + shared `on*` removal helper) + engine tests
  (`inline_handlers.rs`) + the two Gate 1 scripts, all green
  per §3.
- `docs/INLINE_HANDLERS_EVALUATION.md` §§0–6 (plan, design,
  the Boa compilation finding, deviations, gate tallies with
  log-file paths). §7 is parent only — leave the placeholder.
- Logs in `~/workspace/m106-logs/` (builder) with the
  `m105-logs/` layout.
