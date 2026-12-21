# M95 — `Element.style` (CSSStyleDeclaration, live) — PLAN

Parent audit, 2026-11-19 ~18:20 WIB. El: "Selesaikan semua" — the three
named M94 follow-ups, in order: M95 `Element.style`, M96 exception
surfacing, M97 Puppeteer pin upgrade. M79 stays parked, Bab IV stays
excluded (El 2026-11-13).

## §0 — Audit findings (verified against the repo, not assumed)

- **No `Element.style` accessor exists.** The only `"style"` in
  `bindings.rs` is the `<style>` element's own attribute list (:1972)
  and `getComputedStyle`'s snapshot (:3677) — same as M89 §7 found.
  `typeof document.createElement('div').style` is still `"undefined"`
  (M89's one-line proof, re-confirmed by the audit's grep).
- **React's exact need (M89 §1.2):** at module top level,
  `mr = document.createElement("div").style`, then `hr("animationend")`
  does `t in mr`. So the object must be a REAL object where
  `"animation" in style` is true. This is the hard requirement —
  everything else is Tier 1 surface around it.
- **The engine-side machinery already exists.** `CssStyleDeclaration`
  (`veyra-css/src/stylesheet.rs:26`): `declarations: Vec<Declaration>`
  with `get`/`set`/`remove`/`to_css`. `parse_inline_style_for(node)`
  (`veyra-style/src/computed.rs:188`) reads the `style` attribute into
  one. `PropertyId` (`veyra-style/src/properties.rs:6`) has
  `from_name(name)` + `name()` (kebab-case) — the engine's
  known-property table, the single source of truth for the
  property universe. Do NOT hand-write a second list.
- **The write path already exists.** `set id` / `set className`
  (`bindings.rs:3189–3205`): `node.set_attribute(...)` +
  `mark_mutated(state)`; `after_js` polls the flag and
  `note_dom_mutation()` marks style/layout/paint dirty
  (`lib.rs:1558–1620`). A style write that goes through
  `set_attribute("style", ...)` + `mark_mutated` gets invalidation
  for free. `setAttribute` also records an Attributes
  `MutationEvent` — a style write must record one too (it changes
  the `style` attribute).
- **The Proxy precedent exists and is the mechanism. LOCKED:**
  `JsProxy::builder(target).get(...).set(...).delete_property(...)
  .own_keys(...).get_own_property_descriptor(...).has(...).build(ctx)`
  (`bindings.rs:6471`, M49 localStorage) — all six traps including
  `has`, with trap data via
  `ObjectInitializer::with_native_data_and_proto` + `downcast_ref`,
  and per-area caching in `__veyra_refs`. The style object is a
  Proxy with the same shape: trap data = `HostState` + the element's
  `NodeRef`; every trap re-reads the element's `style` attribute
  (parse → operate → write back), so the object is live even if the
  attribute is set directly via `setAttribute`. No cross-tab leak:
  per-tab runtimes, no statics (M41/M42 rule).
- **Detached elements MUST work.** React's case IS a detached div.
  The traps operate on the node directly and must NOT require a
  layout engine or a document (unlike `getComputedStyle`, which
  throws without one). A write on a detached element just sets the
  attribute; `mark_mutated` is harmless there.
- **M89's permanent tests** (`crates/veyra-engine-api/tests/todomvc.rs`,
  2 tests) stay untouched. The diag scripts
  (`diag-todomvc-cdp.mjs`, `diag-todomvc-bidi.mjs`) stay OUTSIDE the
  regression glob (they are `diag-` prefixed).

## §1 — Scope: what ships (Tier 1)

`Element.prototype.style` — one live `CSSStyleDeclaration`-like
object per element, same identity on repeat access (cached per
element in `__veyra_refs`, keyed by the node):

- `cssText` get/set (get serializes the declarations; set parses
  the string and replaces the attribute; invalid declarations are
  dropped by the parser, as in `parse_inline_style`).
- `getPropertyValue(name)` / `setProperty(name, value, priority?)` /
  `removeProperty(name)` / `getPropertyPriority(name)` — kebab-case.
  `setProperty` with an unknown property or an invalid value is a
  no-op, never a throw (CSSOM). `setProperty(name, value,
  "important")` sets `Declaration.important`; anything else for
  priority is ignored (spec: only the empty string and
  `"important"` are valid — anything else is dropped).
- `length` + `item(i)` + indexed access — the list-like surface.
  `item(i)` out of range: verify the CSSOM return (`""` vs `null`)
  against MDN during the build and RECORD the choice in the eval
  (do not guess silently).
- camelCase property access for every `PropertyId` name
  (`backgroundColor` ↔ `background-color`, generated from
  `PropertyId::name()`, plus the `cssFloat` → `float` alias).
  Reads of a known-but-unset property return `""` (spec). Writes
  set the declaration (invalid values ignored, same rule as
  `setProperty`).
- `in` operator: `has` returns true exactly for (1) every
  `PropertyId` camelCase name, (2) every property name present in
  the element's own inline declarations (custom properties
  included), (3) the vendor-prefixed animation/transition names
  React's event system probes — the builder EXTRACTS that list from
  the real bundle (already fetched by the diag scripts) and records
  it in the eval. False for everything else. `get` of an unknown
  name returns `undefined`.
- Custom properties (`--*`) work through
  get/set/removeProperty + `length`/`item`/`cssText` (the
  `Declaration` model already handles them).
- No shorthand expansion: a `margin: 1px` declaration stays a
  `margin` declaration; the cascade already handles shorthands.
- `style` on non-elements stays `undefined` (accessor lives on the
  Element prototype only, like `className`).
- `getComputedStyle` is UNCHANGED (snapshot, stays a snapshot).
- Every mutation path writes through `set_attribute("style",
  decls.to_css())` + `mark_mutated(state)` + an Attributes
  `MutationEvent` (same shape as `setAttribute`'s record, name
  `"style"`).

## §2 — Gates

**Gate 1 — the mount gate + the surface gate.**

- Re-run BOTH diag scripts (`diag-todomvc-cdp.mjs`,
  `diag-todomvc-bidi.mjs`). H1 must flip to MOUNTED: `.todoapp`
  has children, `h1` present. H2's verdict stays "proven"
  (surfacing is M96's job — a bundle-eval throw is still
  invisible to the drivers). Known flakes, diagnostic only: the
  H5 BiDi inconclusive + the §5.4 SendRequest flake (the scripts
  carry the one-shot retry). H1 goes to live todomvc.com (allowed
  target); if the live site is unreachable at gate time, the H4
  local-bundle step (same 236,914-byte bundle served locally) is
  the fallback mount evidence — record which one ran.
- New gate scripts (they JOIN the regression glob — suite 91 → 93):
  `cdp-element-style.mjs` + `puppeteer-element-style-bidi.mjs`
  covering, at minimum: `typeof el.style === "object"`,
  `"animation" in el.style`, unset prop reads `""`, camelCase
  write → attribute updated → computed style reflects it (via
  `getComputedStyle` after a tick), `setProperty`/
  `removeProperty`/`getPropertyPriority`, `cssText` round-trip,
  `length`/`item(i)`/indexed access, invalid-value no-op,
  same-object identity, detached-element read/write, `in` false
  for an unknown name.
- New engine tests (file of the builder's choice, M89 precedent
  is `crates/veyra-engine-api/tests/todomvc.rs`): the same
  assertions at engine level, no network.

**Gate 2 — battery.** Standard `run-battery.sh`. Anchors (M94
parent): default 1397, real-text 1417, no-default 1397, stub 52,
TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check 4336/47.
Expected deltas: +2 gate scripts do NOT change the battery
counts (they are not unit tests); any new unit tests are +N in
default/real-text/no-default and +N in TND-passed — the eval
must account for every delta by name.

**Gate 3 — regressions/raw/gate3/probes.** Standard drivers.
Anchors: regressions 91 → **93** (two new scripts), raw 9/9,
Gate 3 23/23, modern probes 11/11 firstFailure null both
drivers, old probe 3/3 null.

## §3 — Non-goals (do NOT build)

- `.dataset` + `insertAdjacentHTML` (the post-mount `base.js` gap)
  — separate milestone, only relevant once the app mounts. The H1
  gate checks MOUNT (`.todoapp` children + `h1`), not the Learn
  interaction.
- Exception surfacing (`script_errors()` → drivers) — M96.
- A global `CSSStyleDeclaration` constructor (`new
  CSSStyleDeclaration()`) — only `el.style`.
- Shorthand expansion, `CSS.supports` changes, `style` on
  non-elements.
- Any change to `getComputedStyle`, the sharing cache, or the
  fill. Any change to the React bundle or the diag scripts'
  verdict logic (run them as-is).

## §4 — Risks / notes for the builder

- Proxy invariants: the target must stay extensible with no
  non-configurable own properties (the M49 comment at
  `build_storage_proxy` explains why) — the style proxy's target
  likewise carries only trap data. A trap that throws for a
  well-formed access is a bug, not a fallback.
- The `has` trap is the React requirement. Test it FIRST with the
  one-line construct (`"animation" in
  document.createElement('div').style`) before wiring the rest.
- `parse_inline_style` drops invalid declarations silently — a
  `setProperty` with an invalid value must therefore leave the
  attribute UNCHANGED (re-parse the CURRENT attribute, apply the
  change in memory, serialize only on success; never write a
  half-parsed value).
- Logs: `~/workspace/m95-logs/` (builder), parent verifies in
  `~/workspace/m95-logs-v/`. Eval: `docs/ELEMENT_STYLE_EVALUATION.md`
  (§§0–6 builder, §7 parent).
