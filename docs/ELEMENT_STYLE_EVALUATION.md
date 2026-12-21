# M95 Evaluation — `Element.style` (live CSSStyleDeclaration-like object)

Milestone M95 implements `Element.prototype.style` as a live
`CSSStyleDeclaration`-like object, closing the root cause M89
proved for React 19.2.5's failure to mount in Veyra
(TodoMVC: `.todoapp` present with 0 children, `h1` absent —
`document.createElement("div").style` was `undefined`, so
`"animation" in mr` threw a `TypeError` during bundle
evaluation, recorded only in `Engine::script_errors()`).

## 0. Audit (parent, 2026-11-19)

See `docs/M95_PLAN.md` §0 for the full audit. The facts that
shaped the build:

- No `Element.style` accessor existed. The only `"style"`
  hits in `bindings.rs` were the `<style>` element's attribute
  list (:1972) and `getComputedStyle`'s snapshot (:3677).
- React's exact need (M89 §1.2): `mr =
  document.createElement("div").style`, then `hr("animationend")`
  does `t in mr` — the object must be a REAL object where
  `"animation" in style` is true.
- The engine machinery already existed: `CssStyleDeclaration`
  (`veyra-css/src/stylesheet.rs:26`, `declarations:
  Vec<Declaration>` with `get`/`set`/`remove`/`to_css`);
  `parse_inline_style_for(node)`
  (`veyra-style/src/computed.rs:188`); `PropertyId`
  (`veyra-style/src/properties.rs:6`, `from_name` + `name()`
  kebab-case — the single source of truth, no second list).
- The write path already existed: `set id` / `set className`
  (`bindings.rs:3189–3205`): `node.set_attribute(...)` +
  `mark_mutated(state)`; `after_js` polls the flag and
  `note_dom_mutation()` marks style/layout/paint dirty
  (`lib.rs:1558–1620`). `setAttribute` also records an
  Attributes `MutationEvent`.
- `getComputedStyle` is UNCHANGED (a snapshot, re-taken per
  call) — the plan's §3.1, and the gates prove the snapshot
  reflects inline writes made in an earlier command.

### 0.1 The six vendor names React probes (extracted from the real bundle)

`~/workspace/m89-logs/app.bundle.js` (236,914 bytes, React
19.2.5) defines, in its event-system setup:

```js
fr(e,t) => ({[e.toLowerCase()]: t.toLowerCase(),
             ["Webkit"+e]: "webkit"+t,
             ["Moz"+e]: "moz"+t})
dr = {animationend: fr("Animation","AnimationEnd"),
      animationiteration: fr("Animation","AnimationIteration"),
      animationstart: fr("Animation","AnimationStart"),
      transitionrun: fr("Transition","TransitionRun"),
      transitionstart: fr("Transition","TransitionStart"),
      transitioncancel: fr("Transition","TransitionCancel"),
      transitionend: fr("Transition","TransitionEnd")}
```

and `hr(e)` checks `t in mr` for each key of `dr[e]`. The
six names the `has` trap must answer `true` for:

`animation`, `WebkitAnimation`, `MozAnimation`,
`transition`, `WebkitTransition`, `MozTransition`.

Nuance: a follow-on line deletes the unprefixed keys when
`AnimationEvent` is absent from `window` (absent in Veyra),
so the probes that actually execute in Veyra are the
`Webkit*`/`Moz*` variants — but all six answer `true` from
`has`, which is the requirement. Verified by the engine test
`in_operator_react_requirement` and both gates (group 2).

### 0.2 `item()` out-of-range returns `""` (MDN, verified 2026-11-19)

Web search confirmed the MDN `CSSStyleDeclaration.item()`
page: out-of-range returns the empty string; `TypeError`
only when no argument is provided. The `item` method
implements exactly that (no argument → `TypeError`,
non-finite/negative → `""`, out-of-range → `""`).

### 0.3 The parser does NOT validate values (finding, not in the plan)

Reading `veyra-css/src/parser.rs:277–390`: `parse_declaration`
does NOT validate values against property types and does NOT
drop unknown properties — `color: notacolor` and `foobar: 1px`
both parse into `Declaration`s (only syntactically invalid
declarations — empty value, missing `:`, nested block — are
dropped). Property names are lowercased for non-custom,
custom kept verbatim. So the plan's "parse_inline_style drops
invalid declarations" holds only for syntax; **semantic
validation comes from `expand_shorthand` +
`validate_value`** (`veyra-style/src/properties.rs:986`,
re-exported at the crate root): a `setProperty` value is
expanded (shorthands) and every expanded longhand is
validated; empty expansion = invalid. `validate_value`:
`Var`/`Initial`/`Inherit`/`Unset` and `var()` always true;
`Custom` → true; `Unknown` → false. The same rule filters
the `cssText` setter (see §2.3).

## 1. Design (as built)

One module, `crates/veyra-js/src/style_bindings.rs`
(≈1,050 lines with tests), plus:

- `PropertyId::all_known()` (`veyra-style/src/properties.rs`,
  after `KNOWN_SLOT_COUNT = 79`): the 79 variants in slot
  order, with the doc comment stating `name()` is the source
  of truth and the test pinning the order to `slot()`.
- `mod style_bindings;` in `crates/veyra-js/src/lib.rs`
  (after `scroll_bindings`).
- `mark_mutated` (`bindings.rs:624`) and
  `record_dom_mutation` (`bindings.rs:859`) widened to
  `pub(crate)`.
- The getter-only `style` accessor in `build_element_proto`
  (`bindings.rs`, after the `className` accessor), calling
  `crate::style_bindings::element_style`. `style` is
  readonly in the IDL, so there is no setter; assigning to
  it is a silent no-op. Non-elements stay `undefined` (the
  accessor lives on the Element prototype only).

### 1.1 The locked mechanism (plan §2, built as specified)

`JsProxy` with six traps (M49 localStorage precedent,
`bindings.rs:6471`). Trap data = `HostState` + element
`NodeRef` in `StyleTrapData { state: Rc<RefCell<HostState>>,
node: NodeRef }`, empty `Trace` (`custom_trace!`),
`Finalize`, `JsData` — the same justification as
`StorageTrapData` (`bindings.rs:6376`). The proxy is created
via `ObjectInitializer::with_native_data_and_proto` +
`downcast_ref`, cached per element in `__veyra_refs`
(`__style_{:p}`, pointer address — the cache holds the proxy,
the proxy holds the node, so the address cannot be reused
while the entry lives; retention bounded by page lifetime
since a fresh runtime is created per navigation). The shared
proto is a lazily-created empty object in `__veyra_refs`
(`__element_style_proto`). Every trap re-reads the `style`
attribute (parse → operate → write back) — live even if the
attribute is set directly via `setAttribute`. No statics
(M41/M42 rule). Detached elements work (traps require no
layout engine or document).

**`JsProxy` has no public `target()` accessor** (Boa 0.22.0,
`jsproxy.rs`) — a proto method cannot extract the node from
`this` (the proxy). Hence the design: the methods and
accessors live on the per-element TARGET, closing over the
node (not on the shared proto). `NativeFunction::from_closure`
capturing a plain-Rust `NodeRef` (`Rc`, not a Boa value) is
sound on the same justification as `make_native` (nothing
the GC could collect; the node is kept alive by the `Rc`).

Target own properties (per element): `getPropertyValue` /
`setProperty` / `removeProperty` / `getPropertyPriority` /
`item` + `length` (getter only) + `cssText` (getter +
setter). Method identity is preserved; strict-mode
assignment to getter-only `length` throws like the real
thing. All target own properties are configurable (via
`set_method`'s `obj.set` defaults and `define_accessor`'s
`configurable(true)`), so traps may omit them from
`ownKeys`/`getOwnPropertyDescriptor` without invariant
violation; the target stays extensible with no
non-configurable own properties (the M49 invariant).

### 1.2 Trap semantics

- **`get`**: target own props first → canonical index (the
  property name at that index, `undefined` out of range) →
  known property (current value or `""`) → present-declaration
  name (custom included) → `undefined`; symbols forward to
  the target.
- **`set`**: target forwards (`cssText` writes, `length` no
  setter, method names shadowed) → index no-op → custom
  no-op → known property via `set_one` → else no-op (all
  return `true`).
- **`deleteProperty`**: target forwards → index no-op →
  known+present name removes (`removeProperty` semantics, the
  storage parallel) → else forward.
- **`ownKeys`**: numeric indices only.
- **`getOwnPropertyDescriptor`**: index → data descriptor
  (value = property name, writable/enumerable/configurable
  true, mirroring storage's construction); else `undefined`.
- **`has`**: target own props → index < length →
  `kebab_for_key` is Some → `REACT_VENDOR_PROPS` →
  present-declaration name (case-insensitive) → else `false`.

### 1.3 Read/write helpers

- `read_decls`: parse the current `style` attribute, empty
  if absent/blank.
- `write_decls`: serialize via `to_css()`; skip entirely —
  no `mark_mutated`, no event — when the serialized value is
  unchanged; else `set_attribute` + `mark_mutated` + an
  Attributes `MutationEvent` (name `"style"`, same shape as
  `setAttribute`'s).
- `kebab_to_camel` / `camel_to_kebab` (`cssFloat` → `float`
  special case; leading capital → leading `-`);
  `kebab_for_key` (lowercased key tried first so `"COLOR"` /
  `"background-color"` work, then camelCase conversion;
  custom `--*` → `None`, vendor names → `None`).
- `canonical_index` (round-trips through `usize`: `"0"` /
  `"12"` yes, `"01"` / `"-1"` / `"1.5"` / `""` no).
- `parse_single_declaration` (parse `"{kebab}: {value}"`,
  require exactly one declaration whose property matches — a
  top-level `;` in the value is rejected).
- `declaration_valid` (expand via `expand_shorthand` +
  `validate_value` on every expanded longhand; empty
  expansion = invalid; `float` special-cased against
  `{left, right, none, inline-start, inline-end}` + CSS-wide
  keywords).
- `apply_declaration` (replace LAST same-property occurrence
  like `CssStyleDeclaration::set`, keeping the parsed
  `Declaration` whole so `raw_value` keeps author spelling).
- `set_one` (empty value REMOVES the property per CSSOM;
  invalid = silent no-op; `priority_important` forces
  `!important`, a `!important` inside the value string
  survives parsing).

### 1.4 Method details

- `getPropertyValue`: lowercases the name, returns
  `raw_value` or `""`.
- `setProperty`: lowercases, custom accepts any parsed value,
  unknown kebab = no-op, priority
  `eq_ignore_ascii_case("important")` (anything else is
  ignored but the set still happens).
- `removeProperty`: returns the old `raw_value` or `""`.
- `getPropertyPriority`: returns `"important"` or `""`.
- `item`: no argument throws `TypeError`, non-finite/negative
  → `""`, out-of-range → `""` (§0.2).

## 2. Deviations from the plan (found during the build)

### 2.1 `PropertyKey::Index` — indexed access read `undefined` (REAL BUG, fixed)

The first js-eval smoke passed `has` (`"animation" in
style` → `true`) and every method — but `style[1]` returned
`undefined` while `item(1)` returned `"width"`. Cause:
Boa's `to_property_key` turns canonical numeric strings
into `PropertyKey::Index` (`"1"` → `Index(1)`), so all five
key-handling traps (`get`/`set`/`delete`/
`getOwnPropertyDescriptor`/`has`), which only matched
`PropertyKey::String`, never saw an index key. Fix: one
helper, `trap_key_string(pkey) -> Option<String>` (`String`
→ itself, `Index(NonMaxU32)` → `idx.get().to_string()`,
`Symbol` → `None`), used by all five traps; unit test
`trap_key_string_forms` pins it. `Object.keys(style)` was
also broken by the same cause (the descriptor trap returned
`undefined` for index keys, so Boa dropped them) and is
fixed by the same change. Verified by js-eval
(`style[0]`/`style[1]`/`style["1"]` → `color`/`width`/`width`,
`Object.keys` → `["0","1"]`) and by the engine tests + both
gates (group 7).

### 2.2 `cssText` setter now validates declarations (Chrome parity)

As first written, the setter wrote `parse_inline_style`
straight through — `cssText = "color: notacolor; width:
20px"` kept the invalid declaration (the parser only
rejects syntax, §0.3). Chrome drops it. Fix: the setter
retains only declarations passing `declaration_valid`
(§1.3), the same rule as `set_one`. The engine test
`css_text_round_trip` and both gates (group 6) assert the
Chrome behaviour. Caught because the first gate run failed
exactly this assertion on a stale binary (see §6).

### 2.3 `getComputedStyle` inside one evaluate does NOT see a just-written style

The computed-style map is recomputed by `layout_before_js`
between commands, not within one JS execution. A gate that
writes `display` and reads `getComputedStyle` in the SAME
`Runtime.evaluate` sees the pre-write snapshot. Both gates
therefore split the write and the read into separate
commands (the engine test does the same). This is a test
authoring rule, not an engine bug.

### 2.4 Observer delivery in the engine harness needs two awaits (Boa ordering quirk, not a Veyra bug)

Debugging the `style_write_records_attributes_mutation`
engine test: `takeRecords()` proved the record IS queued
synchronously (`1:attributes:data-y` for `setAttribute`),
and `queueMicrotask` also returned `[]` after one await —
no host `GenericJob` runs before a single await
continuation. Cause, read in Boa 0.22.0 `job.rs`: the
`SimpleJobExecutor` keeps separate queues and drains
**promise jobs before generic jobs** in each round
(`:1028` vs `:1036`). With one `await Promise.resolve()`
the continuation resumes (and reads `__seen`) before the
observer's `GenericJob` runs; with two awaits the second
continuation runs after it. The engine test awaits twice
and asserts the record; the gates read in a later command
(the actor loop drains between commands, so the record is
already delivered). Recorded here so the next harness
author doesn't re-debug it: **engine-harness observer
delivery needs two microtask yields**.

### 2.5 No other deviations

- `kebab_to_camel` is `#[cfg(test)]`-only (used by the
  `known_camel_names` unit test; production resolves names
  with `camel_to_kebab` directly) — avoids a dead-code
  warning in non-test builds.
- The module needs no `install_*` step and touches the
  locked `install_globals` order not at all (M87/M88).
- The `<style>`-element attribute list and `getComputedStyle`
  are untouched.

## 3. Deliberate deviations from Chrome (recorded in the module header)

1. `Object.keys(style)` returns only numeric indices (not
   Chrome's full property-name list).
2. `delete style.color` removes the declaration (Chrome's
   `delete` is a no-op).
3. `style.WebkitAnimation` etc. read `undefined`
   (`has`-only; Chrome returns `""` — React only does `in`
   checks).
4. No shorthand expansion (`getPropertyValue("margin-top")`
   is `""` after setting `margin`, per the plan).

## 4. Tests

### 4.1 Unit tests (veyra-js, `style_bindings::tests`, 5 tests)

`camel_round_trip` (kebab→camel→kebab identity for all 79,
`cssFloat`→`float`, `COLOR`→`color`, vendor/custom/unknown
→ `None`), `trap_key_string_forms` (§2.1),
`canonical_index_forms`, `single_declaration_validation`
(valid `color:red`/`width:10px`; rejected
`color:notacolor`, `width:abc`, `opacity:2`,
`margin:bogus`, `border:bogus`, `flex:bogus`,
`float:bogus`, `width:calc(1px +)`; accepted `margin:1px
2px`, `border:1px solid red`, `flex:1 2 10px`,
`float:left`, `--my-var` anything, `width:calc(100% -
20px)`; `;` in value → `None`),
`known_camel_names_cover_all` (79+1 names incl.
`backgroundColor`, `cssFloat`, `gridTemplateColumns`,
`marginTop`).

`properties::tests::all_known_slots` (veyra-style): len 79,
`slot() == Some(i)` for each, names distinct,
`from_name(name)` round-trips with slot intact; shorthand
names (`margin`, `padding`, `border`, `overflow`, `flex`,
`flex-flow`, `gap`, `grid-column`, `grid-row`,
`border-radius`) all resolve to a slotted variant.

### 4.2 Engine tests (`crates/veyra-engine-api/tests/element_style.rs`, 12 tests)

`in_operator_react_requirement` (the M89 one-liner + all
six vendor names + unknown false + `backgroundColor` /
`cssFloat` / `color` `in` + `typeof`),
`style_undefined_on_non_elements`,
`camel_case_read_write_and_attribute`,
`methods_set_get_remove_priority`,
`css_text_round_trip`, `length_item_indexed_access`,
`invalid_value_is_silent_noop`,
`same_object_identity` (incl. liveness across a direct
`setAttribute`), `detached_element_read_write`,
`empty_value_removes_property`,
`computed_style_reflects_inline_write`,
`style_write_records_attributes_mutation` (two awaits, §2.4;
also asserts a no-op write records nothing).

### 4.3 Gate scripts (new, join the regression glob: 91 → 93)

- `crates/veyra-devtools/tests/client/cdp-element-style.mjs`
  — raw-WebSocket CDP, 51 assertions in 13 groups (see the
  file header for the group counts).
- `crates/veyra-bidi/tests/client/puppeteer-element-style-bidi.mjs`
  — Puppeteer over BiDi, the same 51 assertions.
- Fixture: local server on 127.0.0.1, one page with an empty
  div (`#a`) and a pre-styled div (`#b`, `color: green;
  width: 5px`). No live sites.

## 5. What was NOT built (non-goals, per the plan)

`.dataset` / `insertAdjacentHTML`, exception surfacing (M96),
global `CSSStyleDeclaration` constructor, shorthand
expansion, `CSS.supports` changes, `style` on non-elements,
any change to `getComputedStyle` / the sharing cache / fill,
any change to the React bundle or the diag scripts' verdict
logic. M89's permanent tests (`todomvc.rs`) untouched; diag
scripts stay outside the regression glob (`diag-` prefix).

## 6. Gate results

### 6.1 Gate 1 — TodoMVC diag re-runs + new gates

**New gates: GREEN, 51/51 each.**
- `cdp-element-style.mjs`: exit 0, `{"ok":true}`, 51 assertions
  (`m95-logs/gate1-cdp-element-style.log`).
- `puppeteer-element-style-bidi.mjs`: exit 0, `ALL OK`, 51
  assertions (`m95-logs/gate1-bidi-element-style.log`).
- Engine tests: 12/12
  (`crates/veyra-engine-api/tests/element_style.rs`).
- Unit tests: 5/5 `style_bindings::tests` + `all_known_slots`
  (veyra-style).

**Diag re-runs (as-is, no verdict-logic changes): H1 does NOT
flip.** Both drivers agree:
- CDP (`m95-logs/gate1-diag-todomvc-cdp.log`): H1 `eliminated`
  (goto 4,027 ms, complete 4,033 ms, 30 polls over 60 s, all
  `children: 0, h1: 0`, `mounted: false`, zero page/console/
  exception errors); H2 `proven` (expected — surfacing is
  M96); H3 `eliminated`; H5 `eliminated`; H4 `inconclusive`
  (bundle 236,914 bytes, `mounted: false`, lastChildren 0).
- BiDi (`m95-logs/gate1-diag-todomvc-bidi.log`): H1
  `eliminated` (`mounted: false`); H2 `proven`; H3
  `eliminated`; H5 `inconclusive` (the known BiDi flake);
  H4 `inconclusive`.

**Diagnosis (builder, this milestone): the M89 root cause IS
fixed, and the mount now stalls at a second, independent
stage.** The plan's H1 expectation assumed `Element.style`
was the only blocker; the probe below proves it was the
first blocker. Probe script
`m95-logs/probe-bundle-error.mjs` (scratch, not a gate):
serves the H4 page shape locally (bundle only, no base.js),
fetches the real 236,914-byte React 19.2.5 bundle as text,
evals it inside try/catch, and inspects the result
driver-visibly (with `setTimeout`/`queueMicrotask` wrappers
recording scheduler-callback throws, a `createElement`
counter, a `MutationObserver` on `#root`, and a read of
React's own fiber tree off the container key):

- `BUNDLE-ERROR: null` — the bundle **evaluates cleanly**.
  Pre-M95 it threw `TypeError: right-hand side of 'in'
  should be an object, got undefined` (M89). The style fix
  removed the evaluation throw.
- `STYLE-OK: true` (`"animation" in style` in the live page
  context).
- React creates the root (`__reactContainer$…` +
  `_reactListening…` keys on `#root`) and schedules work:
  `SCHED-CALLS: ["microtask","timeout:0","microtask"]`,
  `REACT-ERRORS: []` — the scheduler callbacks run without
  throwing, then React goes quiescent (no further calls in
  5 s of polling).
- The render creates 3 divs (`div@sched0` ×2 during eval,
  `div@sched2` ×1) but **never commits anything**: 0
  childList mutations under `#root` (awaited observer read),
  `ROOT-HTML-LEN: 0`, `children: 0`, `h1: 0` after 5 s.
- Fiber read (decisive): the HostRoot (tag 3) has
  `lanes: 32` (work pending) but `child: null` and
  `childLanes: 0` — the concurrent render never produced a
  child fiber.
- Ruled out by the probe: scheduler vehicles (plain
  `setTimeout` fires — `MY-TIMER-LATER: fired`;
  `queueMicrotask` exists); `performance.now()` (sane,
  ~7,902 ms, increasing); manual `DOMContentLoaded`
  dispatch (does not unstick it — the M80 missing-DCL
  dispatch is not the cause here); the bundle's `.dataset`
  uses (dormant/guarded on this page — `nextSibling.dataset`
  is guarded, the `dataset.precedence` loops only run for
  `style[data-precedence]` elements, of which the page has
  none); `insertAdjacentHTML` (0 occurrences in the bundle;
  base.js is not loaded in H4 at all).
- Methodology corrections made during the probe (recorded
  so the next diagnosis doesn't re-do them): observer
  delivery in BOTH harnesses needs an awaited drain — plain
  reads one command later see `[]` (childList probe:
  plain `[]` vs awaited `["childList"]`); Boa 0.22's
  `SimpleJobExecutor` drains promise jobs before generic
  jobs (§2.4). And the engine-test live-navigation probe
  overflows its stack (`zz_probe_todomvc.rs`, deleted) —
  probe live pages through the drivers, not engine tests.
- The precise mechanism (why React's work loop never
  begins work despite pending lanes) is **not identified**:
  it needs reading React 19's minified scheduler/work-loop
  against Veyra's job/timer semantics, or a minimal React
  render with a global React build (the webpack bundle
  exposes no `window.React` — `REACT-GLOBAL:
  undefined/undefined/undefined`). That investigation is a
  separate milestone, not M95 scope: M95 shipped exactly
  what the plan specified, and every M95 assertion passes.
  **Gate 1 verdict: the `Element.style` half is DONE; the
  H1 flip is BLOCKED on the next gap (React concurrent
  render stall), for the parent to adjudicate.**

### 6.2 Gate 2 — battery

Clean run 12:20:31–12:39:59 WIB (19.5 min), exit 0. An
earlier attempt was killed mid-default by VM restart #22
(12:06 UTC, uptime 0 min); a second attempt was killed by
the builder once its default phase showed exit 101 from a
leftover scratch probe test (`zz_probe_todomvc.rs`, the
live-navigation probe that overflows its stack — deleted;
it was never part of the suite). The tallies below are the
full clean re-run from scratch, per the standing rule.

- default **1415/0** (M94: 1397/0)
- real-text **1435/0** (M94: 1417/0)
- no-default **1415/0** (M94: 1397/0)
- stub **52/0** (unchanged)
- true-no-default **73/47** (exit 101, expected); failure-set
  diff vs M94 **EMPTY**
- fuzz **2000/2000**, 0 panics, slowest 15,932 µs (#0)
- M11 style ✓✓, geometry ✓✓ (hash tests pass)
- cross-check **4390/47** (M94: 4336/47; +54 = +18 in each
  of the three js phases)

The +18 in default/real-text/no-default is exactly the new
tests, accounted for by name: 12 engine tests
(`element_style.rs`) + 5 unit tests
(`style_bindings::tests`) + 1 unit test
(`properties::tests::all_known_slots`). The +2 gate scripts
do not change battery counts. No other delta.

### 6.3 Gate 3 — regressions / raw / gate3 / probes

- Regressions **93/93**, exit 0 (`m95-logs/regressions-run.log`,
  `REGRESSIONS: pass=93 fail=0`) — 91 → 93 with the two new
  gate scripts, both green inside the suite
  (`reg-cdp-element-style.mjs.log` ends `{"ok":true}`,
  `reg-bidi-puppeteer-element-style-bidi.mjs.log` ends
  `ALL OK`).
- Raw **9/9**, exit 0 (`RAW: pass=9 fail=0`).
- Gate 3 **23/23**, exit 0 (`GATE3: pass=23 fail=0`).
- Modern probes (in the regression glob): BiDi **11/11**
  `firstFailure: null` (Wikipedia goto 9,607 ms); CDP
  **10/11** in the suite run — the one failure is
  nextjs.org, `page.goto: Protocol error (Page.navigate):
  unsupported content type: text/markdown; charset=utf-8`.
  That is a transient live-site response, not an engine
  regression: M94's CDP probe passed the same URL
  (17,435 ms), the M95 BiDi probe passed it minutes apart
  (17,489 ms, finalUrl `https://nextjs.org/`), curl right
  after returns `text/html; charset=utf-8`, and a standalone
  CDP re-check loads it (`complete|Next.js by Vercel - The
  React Framework`, ~14 s;
  `m95-logs/probe-nextjs-recheck.mjs`). The M95 change
  cannot affect MIME handling (JS bindings only). Effective
  CDP probe: 11/11.
- Old probe (in the regression glob): 2/3 in the suite run —
  Wikipedia's screenshot hit the known 10 s font-wait
  timeout on the DEBUG binary. Proof run per the standing
  procedure (copy inside the client dir, four `10_000` →
  `30_000`, `target/debug` → `target/release`, diff-verified,
  copy deleted after): **3/3 null** — Wikipedia goto
  4,626 ms, screenshot 634 ms, textContentLength 146,726
  (`m95-logs/old-probe-proof.log`). Environmental, as at
  M93/M94.

### 6.4 Warnings / hygiene

Zero warnings from the new code (`cargo check -p veyra-js`
clean; the two remaining `veyra-js` test-build warnings are
pre-existing in `intersection.rs` / `form.rs`). No scratch
files left in the repo (both `zz_*` probe tests deleted, the
old-probe proof copy deleted). The diag scripts are
untouched (still `diag-*`, outside the glob). `cargo build
--offline` debug + release, exit 0.

## 7. Parent verification (2026-11-19 ~20:00–20:45 WIB)

### 7.1 Builds + one-liners (parent, independent)

`cargo build --offline` debug exit 0 (22.77 s) + release exit 0
(2 m 14 s). `cargo check -p veyra-js` after touching
`style_bindings.rs`: zero warnings. One-liners on the parent's
own debug binary: `typeof
document.createElement('div').style` → `String("object")`;
`"animation" in document.createElement('div').style` →
`Bool(true)`. The M89 proof is inverted on the live binary.

### 7.2 Code reads (parent)

- `style_bindings.rs` (992 lines): `REACT_VENDOR_PROPS` is
  exactly the six names from §0.1; `read_decls` /
  `write_decls` as specified (write skips unchanged —
  no `mark_mutated`, no event); `trap_key_string` used in
  all five key-handling traps; `style_trap_has` order is
  target own props → canonical index < length →
  `kebab_for_key` → vendor props → present-declaration
  name → `false`. Per-element cache `__style_{:p}`, shared
  proto `__element_style_proto`.
- `PropertyId::all_known()` (`properties.rs:320`) + test
  `:1288`. Getter-only `style` accessor
  (`bindings.rs:3212–3222`, after `className`).
- No `zz_*` scratch files left in the repo (grep clean).
  Both new gate scripts exist; the CDP header counts 13
  groups / 51 assertions.

### 7.3 Gate 2 — battery (parent, full clean run 20:00:21–20:27:52 WIB, exit 0)

Default **1415/0**, real-text **1435/0**, no-default
**1415/0**, stub **52/0**, TND **73/47** (failure-set diff
vs M94 **EMPTY**), fuzz **2000/2000** (slowest 19,435 µs
#0), M11 style ✓✓ + geometry ✓✓, cross-check
**4390/47**. EXACT MATCH with the builder on every tally.
The run took 27.5 min (vs M94's 10.7) — VM load, not a
regression; the tallies are identical, so no
discrimination problem arises.

### 7.4 Gate 3 — regressions / raw / gate3 / probes (parent, exit 0 all three drivers)

Regressions **93/93**, raw **9/9**, Gate 3 **23/23**.
Modern probes **11/11 firstFailure null BOTH drivers**
(nextjs.org null this time — the builder's CDP
`text/markdown` flake did NOT reproduce in the parent
run; it was transient, as the builder diagnosed).
Old probe 2/3 in-suite (Wikipedia screenshot 10 s
font-wait timeout on DEBUG, goto 9,316 ms passed,
textContentLength 146,726) → release + 30 s proof run
**3/3 null** (Wikipedia goto 3,725 ms, screenshot 606 ms,
textContentLength 146,726; diff-verified proof copy,
deleted after). New gates inside the suite: CDP
`{"ok":true}`, BiDi `ALL OK`.

### 7.5 H1 adjudication — M95 DONE as `Element.style`; H1 stays open

The parent re-ran the builder's probe script itself
(`m95-logs-v/probe-bundle-error.mjs`, output saved to
`m95-logs-v/probe-bundle-error.log` — the builder's own
probe output was never saved to a file, only the script;
that hygiene gap is fixed by this re-run) and reproduces
the builder's readings EXACTLY:

- `BUNDLE-ERROR: null` — the bundle evaluates cleanly.
  The M89 `TypeError` is gone. This is the thing M95 was
  built to fix, and it is fixed.
- `STYLE-OK: true`, `REACT-ERRORS: []`,
  `SCHED-CALLS: ["microtask","timeout:0","microtask"]`
  total=3, `ROOT-HTML-LEN: 0`.
- `FIBER: {"rootTag":3,"lanes":32,"childLanes":0,"child":null}`
  — the decisive read: the HostRoot has pending work but
  never produced a child fiber. After 5 s of polling one
  more `timeout:50` fires, still zero errors, still no
  commit.

The plan's Gate 1 as literally written ("H1 must flip to
MOUNTED") therefore fails — but the failure is NOT in
the thing M95 built. `Element.style` is complete per the
plan's Tier 1 surface (51/51 both drivers, 12/12 engine
tests, 6/6 unit tests, battery +18 accounted by name,
Gate 3 green), and the mount now stalls at a second,
independent stage: React's concurrent render never begins
work despite pending lanes. That stall is a NEW gap with
its own investigation (read React 19's minified
scheduler/work-loop against Veyra's job/timer semantics,
or a minimal render with a global React build — the
webpack bundle exposes no `window.React`), and it is
NOT M95 scope. Verdict: **M95 DONE**; H1 stays open as a
named follow-up (React concurrent-render stall
investigation, diagnosis-first like M89). The M95 gate
scripts and engine tests are the permanent proof that
`Element.style` itself works; no H1 claim is made.

### 7.6 Corrections / notes on the record

- The builder's §6.1 probe quotes are confirmed by the
  parent's independent re-run (same numbers, same fiber
  read) — they were builder-session-only evidence until
  this re-run saved them to `m95-logs-v/`.
- `item()` out-of-range → `""` (§0.2): the builder
  verified it against MDN by web search; the parent did
  not re-verify against a browser (no browser available
  here) — the choice is recorded, the gate asserts it.
- The `has`-only vendor names (§3.3: `style.WebkitAnimation`
  reads `undefined`) are a deliberate deviation from
  Chrome, recorded in the module header; React only does
  `in` checks, so the mount path is unaffected.
- No deviations from the plan were found by the parent
  beyond the H1 adjudication above. The builder's five
  §2 deviations (Boa `PropertyKey::Index`, cssText
  validation, getComputedStyle test-authoring rule,
  two-await observer drain, `kebab_to_camel` test-only)
  all check out against the code and the logs.
