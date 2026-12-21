# M109 — Inline-handler scope chain Tier 2 (element → form owner → document → global)

## §0. Goal

M106 shipped Tier 1 scope for inline event-handler content attributes:
the compiled function runs with `this` = the element and `event` as
its argument, in the GLOBAL scope. The spec builds a richer scope
chain at compile time. M109 builds it: **element → form owner →
document → global** (innermost first). This closes the M106
follow-up ("Tier 2 scope chain via `with` is feasible in Boa").

Out of scope: `<body>`/`<frameset>` `on*` → window handlers (blocked
on JS load events — M110); the `form`-attribute form owner;
`form.<name>` named-control access; the spec's function name
(`el.onclick.name`); window/document handlers (no content
attributes). Each is a named follow-up in §4.

## §1. Audit facts (pinned from the repo + the live spec)

### §1.1 What M106 built (Tier 1)

- `crates/veyra-js/src/events.rs:245` `compile_inline_handler(ctx,
  state, body)` evaluates `(function(event){\n<body>\n})` in the
  GLOBAL scope and stores the function in `__veyra_refs` as
  `__cb_<ref_id>`. The source is a function EXPRESSION, so the
  compile does not depend on the page's `Function` global.
- The function is CALLED with `this` = the node wrapper and the
  event object as the single argument — via `call_stored_callback`
  (`bindings.rs:951`, `func.call(this, args, ctx)`), from
  `run_phase` (`events.rs:438`). M106's gates assert `this` /
  `event.type` / `event.target` correct. **The scope chain does not
  change `this` or the arguments.**
- Lazy compile at dispatch: `sync_inline_handler` (events.rs:324)
  runs at the TOP of `run_phase` (before the listeners snapshot)
  and from the M101 node getter (compile-on-read). One slot per
  (node, type); most-recent-writer-wins between the IDL setter and
  the content attribute; a compile failure pushes NO entry and
  records the error via the M96 `errors_staging` path ONCE per
  distinct source (the failed source IS recorded as
  `last_attribute`, so the next dispatch does not re-error).
- `HostState::node_inline_handlers: HashMap<(usize, String),
  InlineHandlerState>` (runtime.rs:1060). `remove_live_on_handler`
  / `is_live_on_handler` in bindings.rs guard the M101 IDL path.

### §1.2 The spec (parent-verified verbatim from the live WHATWG HTML Standard, 2026-11-21)

§8.1.8.1, "get the current value of the event handler", steps 5
and 9 — the function is created with `OrdinaryFunctionCreate` and
a scope built at COMPILE time:

> 5. If *element* is not null and *element* has a form owner, let
> *form owner* be that form owner. Otherwise, let *form owner* be
> null.
>
> 9. *scope*: 1. Let *realm* be *settings object*'s realm. 2. Let
> *scope* be *realm*.[[GlobalEnv]]. 3. If *eventHandler* is an
> element's event handler, then set *scope* to
> NewObjectEnvironment(*document*, true, *scope*). 4. If *form
> owner* is not null, then set *scope* to
> NewObjectEnvironment(*form owner*, true, *scope*). 5. If
> *element* is not null, then set *scope* to
> NewObjectEnvironment(*element*, true, *scope*). 6. Return *scope*.

Innermost → outermost: **element → form owner → document →
global**. The scope is built when the handler is COMPILED (the
"get the current value" algorithm compiles once and caches) —
this is the STATIC model (Firefox/Safari): if the element later
moves to another form, the compiled handler keeps the form owner
it was compiled with. Veyra's lazy-compile-at-dispatch + caching
in `node_inline_handlers` already matches this model; M109 must
capture the scope objects at COMPILE time, NOT re-resolve them
per dispatch.

Step 7 (already matched by M106): a body that does not parse as
FunctionBody (or has an early error) → the handler is set to null
and a SyntaxError is reported ONCE. Veyra's M96 staging does
exactly this — no change needed.

### §1.3 Seams that already exist

- `wrap_node(node, ctx, state) -> JsObject` (bindings.rs:1029):
  returns the CACHED wrapper for a node (via `wrapper_cache` /
  `__node_<id>` in `__veyra_refs`), creating it if absent. Works
  for any node, including the document root.
- `HostState.document_root` (runtime.rs): the runtime already
  holds the document's root NodeRef — the document JS object is
  `wrap_node(document_root)`, the same object the `document`
  global holds (installed at bindings.rs:7740).
- `parent_node(node)` (veyra-dom `node.rs`): ancestor walking
  for the form-owner search.
- Boa `with` works: M106 eval §5 probe — `with (__o) { x; }` →
  7. The Tier 2 chain is built with source-level `with`.
- `document.title` EXISTS (bindings.rs:3822 accessor, reading the
  `<title>` element at :3526) — the document-layer gate can use
  `title` as its probe name.

### §1.4 Gaps (what M109 must build)

- **No form-owner tracking anywhere.** No `element.form` IDL
  getter, no `form_owner` helper in the DOM or the engine. The
  form owner must be resolved by walking ancestors for the
  nearest `<form>` — gated on the element being a LISTED element
  (spec §4.10 "listed elements": `button`, `fieldset`, `input`,
  `object`, `output`, `select`, `textarea`). A `<div>` inside a
  `<form>` has NO form owner per the spec — the form layer must
  NOT apply to it.
- **No form named getter.** `form.<name>` (named-control access)
  does not exist in Veyra, so the form layer CANNOT be proven via
  a named control (`q.value`). The form layer is proven via the
  form's OWN properties (`action`, `id`, `method`) instead.
  The named getter is a follow-up (§4).
- **The `form` attribute case is not resolved.** A listed element
  outside any `<form>` whose `form="id"` points at a form in the
  same tree has that form as its owner per the spec. Veyra has no
  `form`-attribute resolution. M109 resolves the ancestor case
  only; the attribute case is a follow-up (§4).

## §2. Design

### §2.1 Compile with the scope captured (static, at compile time)

`compile_inline_handler` gains the node (its caller
`sync_inline_handler` already has it):

```rust
fn compile_inline_handler(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    body: &str,
) -> Result<u64, JsError>
```

At compile time it resolves, in Rust:

1. `element_obj = wrap_node(node, ctx, state)` — the cached
   wrapper, stable identity.
2. `doc_obj = wrap_node(&state.borrow().document_root, ctx,
   state)` — the document wrapper (the same object the
   `document` global holds).
3. `form_obj = form_owner(node)` — `Some(wrap_node(form, ...))`
   or `None` (§2.2).

The three objects are stashed in `__veyra_refs` under
per-handler keys (`__scope_el_<ref>`, `__scope_doc_<ref>`,
`__scope_form_<ref>` when present — same storage the callbacks
already use, `store_in_refs`), then the function is compiled
from a machine-generated source that binds them to locals
BEFORE any `with` is entered:

```js
(function(event) {
  var __d = __veyra_refs.__scope_doc_<N>;
  var __f = __veyra_refs.__scope_form_<N>;   // only when a form owner exists
  var __e = __veyra_refs.__scope_el_<N>;
  with (__d) {
    with (__f) {                              // omitted entirely when no form owner
      with (__e) {
        <body>
      }
    }
  }
})
```

Why this shape, and not a plain nested `with
(__veyra_refs.__scope_...)`:

- The `with` arguments are resolved into `var` locals while NO
  `with` is active yet, so a page expando on the element/form/
  document with a colliding name cannot shadow the lookup — the
  2011 Chrome spoofing class (`event.target.form` spoofable).
  The locals are function-scoped `var`s, looked up lexically.
- The form `with` is OMITTED when there is no form owner.
  `with (null)` / `with (undefined)` throws a TypeError at
  runtime — it must never be emitted.
- `this` is still the node wrapper and `event` is still the
  single argument (the call site is untouched).
- The source stays a function EXPRESSION (not `new Function`),
  so the compile still does not depend on the page's `Function`
  global.

Residual risk, recorded honestly: the stash keys live in
`__veyra_refs`, which page JS can already see and enumerate
(it is the same object that holds every `__cb_<n>` callback —
a page overwriting `__veyra_refs` breaks the whole listener
machinery today, M106). The `var`-locals pattern removes the
NEW shadowing surface the `with` layers introduce; it does not
turn `__veyra_refs` into a security boundary. No claim of
spoof-proofing is made.

### §2.2 Form-owner resolution

New helper in veyra-js (near `events.rs`, or in veyra-dom if
the builder prefers — the walk needs only `parent_node` +
`tag_name_lower`):

```rust
/// The spec's form owner for the ANCESTOR case only: the nearest
/// ancestor <form> of a LISTED element, else None. The `form`
/// attribute case is a follow-up (§4).
fn form_owner(node: &NodeRef) -> Option<NodeRef>
```

- Listed-element gate FIRST: the node's lowercased tag must be
  one of `button`, `fieldset`, `input`, `object`, `output`,
  `select`, `textarea`. Anything else → `None` (a `<div>` in a
  form has no form owner).
- Then walk `parent_node` from the node upward; the first
  ancestor whose lowercased tag is `form` wins. No ancestor
  form → `None`.
- The `form` attribute is NOT consulted (§4 follow-up).

### §2.3 What does NOT change

- `sync_inline_handler`: same shape, same most-recent-writer
  wins, same once-only error recording. Only the call to
  `compile_inline_handler` gains the `node` argument.
- `note_inline_attribute`, `remove_live_on_handler`,
  `is_live_on_handler`, the M101 getter path, the `run_phase`
  call site, and `call_stored_callback`: untouched.
- Compile-failure semantics: unchanged (no entry + M96 staging
  once per distinct source). A failure in the machine-generated
  wrapper eval (not the body) is a Veyra bug — record it the
  same way, once; the gates will catch it because EVERY inline
  handler would break.
- SVG/MathML: same path as M106 (wrap_node works for any node;
  SVG elements are never listed, so they never get a form
  layer).
- RefCell discipline: take the node attribute / document_root /
  form-owner values out FIRST in explicit scopes (the M106
  trap: a `borrow()` temporary in a chained expression outlives
  its statement and a later `borrow_mut()` panics).

## §3. Tests and gates

### §3.1 Engine tests (new `crates/veyra-engine-api/tests/inline_scope_chain.rs`, 7 tests)

Each test loads HTML, dispatches the event the M106 way
(`dispatchEvent` / a synthetic click — reuse the M106 test
helpers), and reads a marker the handler wrote:

1. **Element layer.** `<button id="b1" onclick="window.__seen
   = id">` → `__seen === "b1"`. `id` is the button's own
   property; without the chain it would resolve to the global
   (`undefined`).
2. **Form layer.** `<form action="/submit"><input
   onclick="window.__seen = action">` → `__seen ===
   "/submit"`. The input has no `action` property, so the value
   can only come from the form-owner layer.
3. **Document layer.** A document with `<title>Doc Title</title>`
   and `<div onclick="window.__seen = title">` → `__seen ===
   "Doc Title"`. The div has no `title` property; `window.title`
   is undefined.
4. **Precedence.** `<button title="btn-title"
   onclick="window.__seen = title">` in a document titled
   "Doc Title", with a global `var title = "global-title"` set
   beforehand → `__seen === "btn-title"` (element beats
   document beats global).
5. **No form owner for non-listed elements.** `<form
   action="/submit"><div onclick="window.__seen = action">` →
   `__seen` is `undefined` (the div gets NO form layer even
   though it sits inside the form).
6. **No form owner when outside any form.** `<input
   onclick="window.__seen = action">` with no ancestor form →
   `__seen` is `undefined`.
7. **Throwing handler through the new compile path** (M96
   regression): `<button onclick="throw new
   Error('scope-boom')">` → exactly one error in
   `script_errors()`, and a later handler still runs.

### §3.2 Gate 1 — Puppeteer over BiDi (new `puppeteer-inline-scope-bidi.mjs`)

Same fixture pattern as the M106 gates (`display:block`
buttons — the M106 §4.4 layout quirk: a 40px button occupies
only 19.2px of flow height, so following content overlaps it;
keep the fixture buttons stacked the M106 way). Six
assertions, real clicks through the driver:

1. Element layer (button `id`).
2. Form layer (input `action` from the ancestor form).
3. Document layer (div `title` from `document.title`).
4. Precedence (button `title` beats document `title` beats a
   global `title`).
5. No form layer for a `<div>` inside a form.
6. **Static scope after a move** (the spec model, §1.2): an
   `<input>` compiled inside form A (action "/a"), then moved
   with `formB.appendChild(input)` via `evaluate`, then clicked
   → the handler still reads "/a" (the form owner captured at
   compile time), NOT "/b".

### §3.3 Gate 1 — Playwright over CDP (new `playwright-inline-scope.mjs`)

The same six assertions over CDP (the M106 gates run both
drivers; the scope chain is engine code, so both must agree).

### §3.4 Suites

- The regression runner globs `puppeteer-*.mjs` (BiDi) +
  `playwright-*.mjs` + `cdp-*.mjs` (devtools), so the two new
  gate scripts are picked up automatically. No new raw gate
  (the raw runner is a NAMED list — M109 adds nothing to it).
- Battery / regressions / raw / gate3 / probes as usual.
- Suite 119 → **121** (two new gate scripts).

## §4. Deviations and follow-ups (named, not built)

- **`form` attribute form owner.** A listed element outside any
  `<form>` whose `form="id"` points at a form in the same tree
  has that form as its owner per the spec. Not resolved in M109
  (needs `form`-attribute resolution + an `element.form`
  getter, neither of which exists). Follow-up.
- **Form named access (`form.<name>`).** The `with (form)`
  layer's classic observable is a named control (`q.value`
  where the form has `<input name="q">`). Veyra has no
  HTMLFormElement named getter, so the form layer is proven
  via form OWN properties only. Follow-up: the named getter.
- **Function name.** The spec creates `function
  <name>(event) {...}` (step 9) — `el.onclick.name` is
  `"onclick"`. Veyra compiles an anonymous function
  expression, so `.name` reads `""`. One-line change in the
  same function, but out of this milestone's scope. Follow-up.
- **Window/document handlers.** No content attributes on
  `Document`/`Window`; `<body>`/`<frameset>` `on*` → window
  stays blocked on JS load events (M110).
- **Static scope is spec-correct, not a bug.** A moved element
  keeps the form owner captured at compile time until its
  attribute changes and it recompiles (gate §3.2.6 proves it).

## §5. Verification (parent)

Parent verifies independently: own builds (debug + release),
own Gate 1 runs (both drivers), own unit tests, battery,
regressions, raw, Gate 3, probes, and a spot-check of the
spec steps against the live WHATWG standard — then writes §7
in `docs/INLINE_SCOPE_CHAIN_EVALUATION.md` and does the
wrap-up (ENGINE_DECISIONS §116, ARCHITECTURE §3.112,
ROADMAP, COMPATIBILITY "Since M109" when behavior changed,
MEMORY.md, goal entry).

## §6. Risks

- The wrapper source is machine-generated: a quoting bug
  breaks EVERY inline handler at once. The regression suite
  (119 scripts, incl. the M106 gates) catches it — run the
  full regressions before declaring the gate green.
- `wrap_node` inside `compile_inline_handler` takes `&mut
  Context` and borrows `state` — respect the M106 RefCell
  discipline (explicit scopes, values out first).
- The `var`-locals pattern (§2.1) must resolve all three
  objects before ANY `with` is entered; a `with` argument
  that names a stash key directly re-opens the shadowing
  hole. The engine test 4 (precedence) plus a code read in §7
  are the guards.
