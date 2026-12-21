# M109 Evaluation — Inline-handler scope chain Tier 2

## §0. What M109 built

M106 shipped Tier 1 scope for inline event-handler content
attributes: the compiled function ran with `this` = the element
and `event` as its argument, in the GLOBAL scope. M109 builds
the spec's scope chain at compile time (WHATWG HTML §8.1.8.1
step 9): **element → form owner → document → global**,
innermost first. `page.evaluateOnNewDocument` is unaffected;
this milestone is purely about what unqualified names resolve
to inside an `onclick="..."` body.

## §1. What shipped

### §1.1 `form_owner` (new, `crates/veyra-js/src/events.rs`)

The spec's form owner for the ANCESTOR case only: the nearest
ancestor `<form>` of a LISTED element (`button`, `fieldset`,
`input`, `object`, `output`, `select`, `textarea` — WHATWG
HTML §4.10), else `None`. The listed-element gate runs FIRST:
a `<div>` inside a `<form>` has NO form owner. The `form`
attribute case is NOT resolved (§4 follow-up).

### §1.2 `compile_inline_handler` gains the node + the scope capture

`compile_inline_handler(ctx, state, node, body)` — the caller
`sync_inline_handler` already had the node. At compile time
it resolves, in Rust:

1. `element_obj = wrap_node(node)` — the cached wrapper,
   stable identity.
2. `doc_obj = wrap_node(document_root)` — the same object the
   `document` global holds (installed at `bindings.rs:7740`).
3. `form_obj = form_owner(node).map(wrap_node)` — `None` when
   there is no form owner.

The three objects are stashed in `__veyra_refs` under
per-handler keys (`__scope_el_<ref>`, `__scope_doc_<ref>`,
`__scope_form_<ref>` when present — same storage the
callbacks already use) and bound to `var` locals (named with
the ref id, so no two handlers share a name) BEFORE any
`with` is entered:

```js
(function(event){
var __veyra_scope_d_<N> = __veyra_refs.__scope_doc_<N>;
var __veyra_scope_f_<N> = __veyra_refs.__scope_form_<N>; // only with a form owner
var __veyra_scope_e_<N> = __veyra_refs.__scope_el_<N>;
with (__veyra_scope_d_<N>) {
with (__veyra_scope_f_<N>) { // omitted entirely when no form owner
with (__veyra_scope_e_<N>) {
<body>
}
}
}
})
```

- The form `with` is OMITTED when there is no form owner
  (`with (null)` throws a TypeError at runtime — it must
  never be emitted).
- `this` is still the node wrapper and `event` is still the
  single argument (the call site is untouched).
- The source stays a function EXPRESSION (not `new Function`),
  so the compile still does not depend on the page's
  `Function` global.
- The ref id is allocated BEFORE building the source (the
  stash keys carry it). A compile failure drops the stashed
  scope objects again (`delete_from_refs`), so a failed
  compile leaves nothing behind in `__veyra_refs`.
- RefCell discipline: the scope objects are resolved FIRST in
  explicit scopes — no `borrow()` is held across a
  `wrap_node` / `store_in_refs` call (the M106 trap).

### §1.3 `HTMLElement.title` (new, `crates/veyra-js/src/bindings.rs`)

Reflects the `title` content attribute, default `""` (spec),
mirroring the `id` accessor directly above it. This was a
plan correction found by the first test run (§2.2): the
precedence test needs an element property named `title`, and
Veyra had no `HTMLElement.title` at all — the only `title`
accessor in the codebase was `document.title`.

### §1.4 Tests and gates

- Engine tests: new `crates/veyra-engine-api/tests/inline_scope_chain.rs`,
  7 tests (§3.1).
- Gate 1 Puppeteer over BiDi: new
  `crates/veyra-bidi/tests/client/puppeteer-inline-scope-bidi.mjs`,
  6 assertions (§3.2).
- Gate 1 Playwright over CDP: new
  `crates/veyra-devtools/tests/client/playwright-inline-scope.mjs`,
  the same 6 assertions (§3.3).
- No new raw gate (the raw runner is a NAMED list — M109
  adds nothing to it). The two new gate scripts are picked up
  by the regression runner's glob automatically.

## §2. Findings during the build

### §2.1 Probe corrections (plan text was wrong in two places — both caught before the gates)

1. **Form layer: `method`, not `action`.** The plan's engine
   test 2 reads `form.action` (`"/submit"`). `form.action` is
   the RESOLVED URL (`form.rs:449` `form_action_url`), and
   against a `data:` document URL the resolution fails and
   the getter reads `""` — so the plan's probe would read
   `""` in every engine test. `form.method` (lowercased
   attribute, default `"get"`, no URL involved) is the
   correct probe: `<form method="post">` → `"post"`. The
   driver gates use `method` too, so one probe name proves
   the layer in both suites.
2. **Document layer: `readyState`, not `title`.** The plan's
   engine test 3 reads `title` expecting the document title.
   The element's own `title` IDL shadows the document layer
   — exactly as in a real browser — so a `<div>` without a
   `title` attribute would read `""` (its own reflected
   attribute), not `"Doc Title"`. `readyState` is a
   document-only property (no element has it, no global
   does): after navigation it reads `"complete"`.

### §2.2 `HTMLElement.title` did not exist

The first run of the engine tests went 6/7: the precedence
test read `"Doc Title"` (the document layer) instead of
`"btn-title"` (the element layer). The button wrapper had no
`title` property at all — Veyra implemented `document.title`
only. M109 adds the `HTMLElement.title` reflection (§1.3);
after it, the suite is 7/7 and the M106 suite stays 9/9.
The precedence test as specified in the plan now passes
unchanged.

### §2.3 Local names carry the ref id

The plan's §2.1 shows short local names (`__d`, `__f`,
`__e`). The implementation uses `__veyra_scope_d_<N>` /
`__veyra_scope_f_<N>` / `__veyra_scope_e_<N>` instead: the
`var`-locals pattern closes the shadowing hole only if the
names cannot collide with a page expando on the document /
form / element, and a per-handler unique name is strictly
stronger than a fixed short one. The residual risk is
unchanged from the plan: `__veyra_refs` itself is page-visible
(it holds every `__cb_<n>` callback), so this is not a
security boundary — only the NEW shadowing surface the
`with` layers introduce is removed.

## §3. Spec findings

- WHATWG HTML §8.1.8.1, "get the current value of the event
  handler", steps 5 + 9 (parent-verified verbatim from the
  live standard in the plan): the scope is built at COMPILE
  time — GlobalEnv → NewObjectEnvironment(document) →
  NewObjectEnvironment(form owner, if non-null) →
  NewObjectEnvironment(element). M109 implements exactly
  this order, with the scope objects captured at the
  lazy-compile point (the spec's STATIC model: a moved
  element keeps the form owner it was compiled with — proven
  by gate assertion (6)).
- Step 7 (unparsable body → handler null + SyntaxError
  reported once) was already matched by M106's M96 staging;
  M109 preserves it (engine test 7 proves the throwing
  variant through the new compile path: exactly one error,
  later handlers still run).

## §4. Deviations and follow-ups (named, not built)

- **`form` attribute form owner.** A listed element outside
  any `<form>` whose `form="id"` points at a form in the same
  tree has that form as its owner per the spec. Not resolved
  (needs `form`-attribute resolution + an `element.form`
  getter, neither of which exists).
- **Form named access (`form.<name>`).** The `with (form)`
  layer's classic observable is a named control (`q.value`
  where the form has `<input name="q">`). Veyra has no
  HTMLFormElement named getter, so the form layer is proven
  via form OWN properties only.
- **Function name.** The spec creates `function
  <name>(event) {...}` — `el.onclick.name` is `"onclick"`.
  Veyra compiles an anonymous function expression, so `.name`
  reads `""`.
- **Window/document handlers.** No content attributes on
  `Document`/`Window`; `<body>`/`<frameset>` `on*` → window
  stays blocked on JS load events (M110).
- **Static scope is spec-correct, not a bug.** A moved element
  keeps the form owner captured at compile time until its
  attribute changes and it recompiles (gate assertion (6)).

## §5. Tallies

- Gate 1 Puppeteer over BiDi (`puppeteer-inline-scope-bidi.mjs`):
  exit 0, 6 OK-lines (6 assertions). Log
  `m109-logs/gate1-puppeteer-inline-scope-bidi.log`.
- Gate 1 Playwright over CDP (`playwright-inline-scope.mjs`):
  exit 0, 6 OK-lines (6 assertions). Log
  `m109-logs/gate1-playwright-inline-scope.log`.
- Engine unit `inline_scope_chain`: **7/7**; M106
  `inline_handlers` re-run after the `title` addition: **9/9**;
  BiDi lib: **81/81** (unchanged from M108 — M109 touches no
  BiDi code).
- Battery (01:30–02:01 UTC): default **1508/0**, realtext
  **1528/0**, nodefault **1508/0** (clean — no DNS flake),
  stub **52/0**, TND **73/47** (two independent counts agree:
  raw-grep sum 73/47 AND paired count incl. lib targets
  73/47; failing binaries identical to the M107/M108
  baseline: 3/10, 2/2, 0/14, 0/12, 0/9), fuzz **2000/2000**
  (0 panics, slowest 924 µs #1710), M11 ✓✓
  (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged`), cross-check **4669/47**
  = 4648 + 3×7. Every phase is exactly +7 over M108 — the
  7 new engine tests, nothing else moved.
- Regressions: **121/121**, fail=0 (119 + the 2 new gate
  scripts, picked up by the glob automatically).
- Raw: **11/11**. Gate 3: **23/23**.
- Probes modern: **11/11 BiDi + 11/11 CDP** (counted from
  the regressions logs, `firstFailure: null` per site). Old
  probe: **3/3 as-run** (example, hackernews, wikipedia all
  `firstFailure: null` — no release proof needed this time).
- Suite 119 → **121**.

## §6. Gate 1 detail

Both drivers run the same six assertions on one page load
(one fixture, no reloads — the M105 BiDi isolated-realm gap
is respected: no `waitForSelector`, no second navigation):

1. Element layer — the button reads its own `id` (`"el"`).
2. Form layer — the input reads the form's `method`
   (`"post"`), via `el.click()` to avoid the driver
   hit-test on the input.
3. Document layer — the div reads `readyState`
   (`"complete"`).
4. Precedence — the button's `title` (`"btn-title"`) beats
   the document title (`"Doc Title"`) beats the global `var
   title` (`"global-title"`).
5. No form layer for a `<div>` inside a form (`undefined`).
6. Static scope — the input compiled inside form A
   (`method="post"`), moved into form B (`method="get"`)
   via `appendChild`, still reads `"post"` on the next click.

The M106 §4.4 fixture pattern is reused (`display:block`
buttons, 120×40); driver clicks on the buttons/divs,
`el.click()` via `evaluate` for the input.

## §7. Parent verification (parent only)

### §7.1 Code reads (own)

- `form_owner` (events.rs:245): listed-element gate first (`button|fieldset|input|object|output|select|textarea`), then a `parent_node` walk for the nearest `<form>`; else `None`. Exactly as the plan designed.
- `compile_inline_handler` (events.rs:286): scope objects resolved first in explicit scopes (the M106 RefCell discipline the plan required); ref id allocated before the source is built; stashed under `__scope_el/doc/form_<ref>`; `var __veyra_scope_<d|f|e>_<ref>` locals assigned BEFORE any `with`; the form `with` is omitted entirely when there is no form owner (no `with (null)`); eval failure drops the stashed scope objects. One nit: the two post-eval non-function branches return `Err` WITHOUT dropping the stash — unreachable for this source shape (a parenthesized function expression always yields a function), recorded, not fixed.
- `HTMLElement.title` (bindings.rs:3433): accessor on the shared element proto (`build_element_proto`, line 2929), mirroring `id` directly above; getter reflects the `title` content attribute, default `""`; setter writes the attribute + `mark_mutated`. Spec-correct for HTML elements. Note: it sits on the shared Element proto, so SVG/MathML elements also get a `title` IDL they do not have in the spec — the same over-application class as the existing shared-proto accessors, named, not blocking.
- `form.method` (bindings.rs:2708): lowercased via `form_method` (form.rs:438), invalid → `"get"`. `form.action` confirmed resolved-URL (`form_action_url`, form.rs:449): against a `data:` document URL the base parse fails → `""` — the builder's §2.1.1 probe substitution is correct.

### §7.2 Own tallies (all match the builder)

- Gate 1: BiDi 6/6, CDP 6/6, exit 0, own builds.
- Unit: engine `inline_scope_chain` 7/7, `inline_handlers` 9/9, BiDi lib 81/81.
- Battery (own runs, `~/workspace/m109-logs-v/`): default **1508/0**, realtext **1528/0**, nodefault **1508/0** (clean — no DNS flake this time), stub 52/0, TND **73/47** (raw-grep AND paired count including lib targets agree; failing binaries identical 3/10, 2/2, 0/14, 0/12, 0/9), fuzz 2000/2000 (0 panics, slowest 963 µs #1710), M11 ✓✓, cross-check **4669/47** (= 4648 + 3×7 — every phase exactly +7 over M108, the 7 new engine tests, nothing else moved).
- Regressions **121/121**, raw 11/11, Gate 3 23/23.
- Probes (inside the 121/121 regressions run): modern 11/11 both drivers (all sites `firstFailure: null`); old probe 3/3 as-run (Wikipedia goto 8,490 ms, innerText 109,512, textContent 146,729) — no release proof needed.

### §7.3 Deviations 1–4 — accepted

1. `method` not `action` — correct (resolved-URL semantics, verified in code).
2. `readyState` not `title` — correct (every HTMLElement has a `title` IDL after this milestone; the div reading `""` is itself an element-layer precedence proof).
3. `HTMLElement.title` added — correct reflection, verified.
4. Scope locals `__veyra_scope_<d|f|e>_<ref>` — strictly stronger than the plan's `__d/__f/__e`.

### §7.4 Verdict

GREEN. Suite 119 → **121**.
