# Veyra Milestone 7 — Implementation Plan (JS Runtime + DOM Integration)

Status: in progress (2026-11-07). Verified baseline before M7:
`cargo test` **242/242 green** (M1–M6), `cargo build` zero warnings.
**Do not rewrite M1–M6. Do not implement the shell, image decoding,
`fetch`/`XMLHttpRequest`/`WebSocket`, or the resource loader.**
M7 is exactly what El ordered (2026-11-07): JS runtime integration
first, then bindings, script execution, DOM mutation + re-render, and
the event system — so JavaScript can actually interact with the
engine that already exists. The resource loader (external
`<script src>`, external CSS, images) is the NEXT milestone (M8),
explicitly not M7.

Read first: `docs/ENGINE_DECISIONS.md` §4 (Boa 0.21/0.22 chosen,
QuickJS fallback, V8/SpiderMonkey rejected), `docs/ROADMAP.md`
Phase 4, `crates/veyra-dom/src/event.rs` (`Event`,
`dispatch_event`, target+bubble only), `crates/veyra-dom/src/
traversal.rs` (`get_element_by_id`, `query_selector_all_simple` —
SIMPLE selectors only), `crates/veyra-dom/src/document.rs`
(`create_element`, `create_text_node`, `title`,
`get_element_by_id`, `get_elements_by_tag_name`),
`crates/veyra-dom/src/node.rs` (`get/set_attribute`, `text_content`),
`crates/veyra-html/src/tokenizer.rs` (`<script>` is raw text —
verbatim source is available), `crates/veyra-engine-api/src/lib.rs`
(`load_html`, `mark_styles_dirty`, the dirty-flag chain),
`docs/NETWORKING_EVALUATION.md` §6 (spike pattern to imitate).

## Audit findings (verified 2026-11-07, do not re-assume)

- `veyra-dom` HAS: `get_element_by_id`, `get_elements_by_tag_name`,
  `get_elements_by_class_name`, `query_selector_all_simple` (type /
  class / id / simple compound only — NO combinators, NO
  pseudo-classes), `create_element` / `create_text_node` /
  `create_comment`, `get/set_attribute`, `text_content(node)`,
  `Document::title/head/body`.
- `veyra-dom` does NOT have: a full `querySelector` (combinators,
  attribute selectors, `:nth-child`, etc.), `innerHTML` get/set,
  `classList`, `children`/`childNodes` accessors as API, `style`
  object, capture phase, `stopPropagation`.
- M1 events (`event.rs`): `Event` struct + `dispatch_event(target,
  event) -> bool`, target phase + bubble only. No capture, no
  stopPropagation, no `preventDefault` tracking beyond the struct
  field (check what `Event` already carries before assuming).
- `<script>` content reaches the DOM as raw text (tokenizer treats
  it verbatim). Scripts are currently inert — nothing executes them.
- `boa_engine` is NOT in the cargo registry cache — the spike must
  fetch it. `ENGINE_DECISIONS.md` §4 records Boa 0.21/0.22, ~94%
  Test262 (v0.21, Oct 2025), register-based VM, no JIT.
- The engine is synchronous; the JS runtime must fit that model
  (same discipline as M6's tokio `block_on` — no async leaking into
  `Engine`).

## Spike (do this FIRST, record verbatim in `JS_EVALUATION.md`)

1. `cargo fetch` for `boa_engine` (latest 0.21/0.22 that resolves on
   rustc 1.99.1) in a scratch manifest. Record the exact version.
   Try a minimal eval: `1 + 2`, a closure, an exception, `async`
   function + awaited promise, `queueMicrotask`. Record what works.
2. Embedding API surface actually present in that version: `Context`
   creation, registering a native function, getting/setting globals,
   converting a Rust error into a JS exception and back, draining
   microtask jobs (`run_jobs` or equivalent — record the real name),
   ES module support (present? behind what flag?).
3. **Interrupt / timeout mechanism:** does this Boa version expose
   any way to stop a long-running script (interrupt handler, fuel,
   instruction limit)? Record the finding honestly. If none exists,
   M7 documents "no preemption — a looping script blocks the
   engine" as a gap and enforces only a per-script SIZE cap (see
   below). Do NOT fake a timeout.
4. Measure: `Context` creation time and a trivial eval time
   (median of 7, release) — the baseline for the bench section.

If Boa cannot be fetched or built on rustc 1.99.1, STOP and report:
do NOT switch to QuickJS unilaterally (the fallback decision is
El's, per `ENGINE_DECISIONS.md` §4), do NOT hand-roll a JS engine,
do NOT claim JS works.

## Architecture (no circular dependencies)

```
veyra-js (depends: veyra-dom, veyra-style [selector matching for querySelector],
          veyra-html [fragment parsing for innerHTML], boa_engine)
  feature `js` (default ON) — the whole runtime; without it scripts are inert
veyra-engine-api (depends on veyra-js; feature `js` default ON, forwarded)
veyra-dom (small extensions only: capture + stopPropagation in event.rs — see below)
veyra-style (small extension only: expose selector matching for arbitrary DOM queries — see below)
veyra-cli (adds: `veyra js`, `veyra js-eval`, `veyra js-fuzz`, JS benches)
```

## veyra-js — public API contract (exact names; note deviations in docs)

```rust
// runtime.rs
#[derive(Debug, Clone, PartialEq)]
pub enum JsValue { Undefined, Null, Bool(bool), Number(f64), String(String), Object(JsObjectId) }
pub type JsObjectId = u64; // opaque handle; objects live inside the runtime
#[derive(Debug, Clone)]
pub struct JsError { pub message: String, pub filename: Option<String>, pub line: Option<u32> }
impl fmt::Display + std::error::Error for JsError;

/// The seam for a future engine swap. Covers evaluation, jobs and
/// console only — see the honesty note below.
pub trait JsRuntime {
    fn eval(&mut self, source: &str, filename: &str) -> Result<JsValue, JsError>;
    fn drain_jobs(&mut self) -> usize;                 // microtasks run; returns jobs run
    fn console_logs(&self) -> &[ConsoleEntry];
    fn clear_console(&mut self);
}
#[derive(Debug, Clone)]
pub struct ConsoleEntry { pub level: ConsoleLevel, pub message: String }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleLevel { Log, Info, Warn, Error }

/// Concrete Boa implementation. Bindings are implemented against
/// `BoaRuntime` directly (see honesty note); the trait covers the
/// engine seam, not every binding call.
pub struct BoaRuntime { ... }
impl BoaRuntime {
    pub fn new(document: DocumentHandle) -> Result<Self, JsError>; // installs window/document/console/timers
    pub fn new_empty() -> Result<Self, JsError>;                   // no DOM (for js-eval)
    pub fn eval(&mut self, source: &str, filename: &str) -> Result<JsValue, JsError>;
    pub fn drain_jobs(&mut self) -> usize;
    pub fn tick(&mut self, now: std::time::Instant) -> usize;      // fires due timers, then drains jobs; returns timers fired
    pub fn console_logs(&self) -> &[ConsoleEntry];
    pub fn script_errors(&self) -> &[JsError];
}
impl JsRuntime for BoaRuntime { ... }
```

**Honesty note (write it in `JS_EVALUATION.md` §decisions, do not
hide it):** a fully engine-agnostic binding layer would need an
object-handle abstraction over every DOM projection. M7 binds
against `BoaRuntime` concretely and keeps the `JsRuntime` trait for
eval/jobs/console, so a future QuickJS swap replaces the runtime +
bindings together. The trait is the seam; it is not a claim that
bindings are engine-independent today.

```rust
// bindings.rs — what JS can see (all Veyra code, not Boa's)
// window (the global object):
//   window.document, window.console,
//   window.setTimeout(fn, ms) -> id, window.setInterval(fn, ms) -> id,
//   window.clearTimeout(id), window.clearInterval(id),
//   window.location (read-only: { href } — the setter is ABSENT in M7;
//     assigning location.href is a navigation and belongs to M8/shell work)
//   NOT exposed in M7 (never as stubs): alert, fetch, XMLHttpRequest,
//   WebSocket, localStorage/sessionStorage, navigator, history.
// document:
//   documentElement, head, body, title (get/set),
//   getElementById(id), getElementsByTagName(tag),
//   getElementsByClassName(class),
//   querySelector(sel), querySelectorAll(sel) — FULL selectors via
//     veyra-style's matcher (see veyra-style extension below),
//   createElement(tag), createTextNode(data), createComment(data)
// Element / Node (shared base where it fits):
//   nodeType, nodeName, parentNode, parentElement, childNodes, children,
//   tagName, id, className (get/set), textContent (get/set),
//   innerHTML (get = serialize children; set = parse fragment, replace children),
//   getAttribute / setAttribute / removeAttribute / hasAttribute,
//   appendChild / removeChild / insertBefore / replaceChild,
//   addEventListener(type, fn[, options]) / removeEventListener(type, fn),
//   click() — dispatches a click event on the element.
// console: log / info / warn / error — collected into the runtime log
//   buffer (and printed by the CLI); no other console methods in M7.
// Event (the object listeners receive):
//   type, target, currentTarget, preventDefault(), stopPropagation()
//   (stopPropagation is REAL — implemented in veyra-dom, see below).
//   `bubbles`/`cancelable` are readable properties.
```

`querySelector` needs full selector matching: expose from
`veyra-style` a public function such as
`pub fn matches_selector(node: &NodeRef, selector: &str) -> Result<bool, SelectorError>`
built on the existing parser + matcher (do NOT re-implement selector
parsing in veyra-js, do NOT use the `query_selector_all_simple`
subset and call it `querySelector`). If the existing matcher cannot
be reused standalone, record that as a deviation and implement the
narrowest honest subset — but the default is reuse.

`innerHTML` setter parses the fragment with the existing
`veyra-html` fragment parser (the M1 fragment model §13.4 — check
its public entry point; do not write a second parser).

Timers: `setTimeout`/`setInterval` store the JS function + due
`Instant`; `BoaRuntime::tick(now)` fires due timers in due order,
then drains microtask jobs. Timers are driven by the caller
(`Engine::tick_js(now)`); there is no background thread and no
sleeping in the library. A timer callback that throws records a
script error and never crashes the engine. `setInterval` keeps
firing until cleared; intervals are NOT persisted across navigation
(the runtime is per-document — see lifecycle).

## Script execution (`executor.rs` + engine integration)

```rust
pub struct ScriptEntry { pub source: String, pub defer: bool, pub async_: bool, pub order: usize }
pub fn collect_scripts(doc: &Document) -> Vec<ScriptEntry>; // <script> in tree order; inline only (no src or empty src); type absent or text/javascript only — type=module and other types are SKIPPED and counted (skipped_modules, skipped_types)
pub fn run_scripts(runtime: &mut BoaRuntime, scripts: &[ScriptEntry]) -> ScriptRunOutcome;
pub struct ScriptRunOutcome { pub ran: usize, pub errors: Vec<JsError>, pub skipped_modules: usize, pub skipped_types: usize }
```

Ordering rules (the "bertahap" El asked for — the queue exists now,
full timing fidelity comes with external scripts in M8):
- Non-defer, non-async inline scripts run first, in document order.
- `defer` inline scripts run after them, in document order.
- `async` inline scripts run in document order at the earliest point
  the executor reaches them (in M7 there is no fetch interleaving,
  so this is document order too — document that collapse honestly;
  the queue preserves the async flag so M8 can change the timing
  without changing the data model).
- A script that throws records its `JsError` and does NOT stop later
  scripts. `Engine::script_errors()` exposes them.
- Per-script size cap: 1 MiB default (configurable via
  `Engine::set_max_script_bytes`); a larger script is skipped and
  recorded as an error, never truncated silently.

Runtime lifecycle: one `BoaRuntime` per loaded document, owned by
`Engine`, created on `load_html`/`navigate` (after parsing, before
`run_scripts`), destroyed on the next navigation. `Engine` additions:
```rust
pub fn set_scripts_enabled(&mut self, enabled: bool); // default true; false = scripts parsed but never executed
pub fn scripts_enabled(&self) -> bool;
pub fn run_scripts(&mut self) -> ScriptRunOutcome;    // runs the current document's inline scripts (idempotent guard: each script runs once per document load)
pub fn script_errors(&self) -> &[JsError];
pub fn console_logs(&self) -> &[ConsoleEntry];
pub fn tick_js(&mut self, now: std::time::Instant) -> usize; // timers + microtasks
pub fn dispatch_event(&mut self, node: &NodeRef, event_type: &str) -> bool; // synthetic dispatch for tests/shells
pub fn dispatch_click(&mut self, node: &NodeRef) -> bool;
pub fn set_max_script_bytes(&mut self, bytes: usize);
```
`load_html`/`navigate` run scripts automatically (when enabled and
the `js` feature is on). Without the `js` feature, or when disabled,
scripts are inert and the DOM is exactly as parsed (test this).

## DOM mutation + re-render

Every binding that mutates the DOM (`textContent`/`innerHTML`
setters, `appendChild`/`removeChild`/`insertBefore`/`replaceChild`,
`setAttribute`/`removeAttribute`, `className`/`id`/`title` setters)
must call one invalidation point,
`Engine::note_dom_mutation()`, which marks styles dirty (existing
`mark_styles_dirty`) and paint + compositor dirty through the
existing chain — so the next `composite_now()` re-runs
style/layout/paint and the change is visible in pixels. There is
exactly one such function; bindings must not each invent their own
invalidation. Tests must prove the pixel change (see below), not
just the DOM change.

## Event system (extends `veyra-dom/src/event.rs` — small, real)

Implement in `veyra-dom` (not in veyra-js):
- **Capture phase:** listeners registered with `{ capture: true }`
  run top-down from the document root to the target's parent, before
  the target phase. (M1 had target+bubble only.)
- **`stopPropagation()`:** stops the walk immediately (no further
  capture/bubble listeners). `stopImmediatePropagation` is NOT in
  M7 — document it.
- **`preventDefault()`:** recorded on the `Event` (`default_prevented`
  flag, readable from JS and from Rust after dispatch). M7 has no
  default actions for click/input/submit yet (no form submission, no
  navigation from clicks) — document that the flag is recorded and
  testable, and the default action itself arrives with the feature
  that owns it.
- Listener identity for `removeEventListener`: a listener is
  identified by (type, capture, function identity). Boa function
  identity must be compared by the runtime's object identity — the
  implementer owns getting this right; test add→remove→dispatch
  (handler must NOT run).
- Event types wired in M7: `click`, `input`, `submit`. Nothing else
  is dispatched by the engine in M7 (no `load`/`DOMContentLoaded`
  events yet — document; scripts run after parse, so pages do not
  need them in M7, but pages that listen for them will silently
  never fire — say so in the docs and the final message).
- `Event` fields visible from JS: `type`, `target`,
  `currentTarget`, `bubbles`, `cancelable`, `defaultPrevented`,
  `preventDefault()`, `stopPropagation()`.

## Security (non-negotiable, test the negative cases)

- No `fs`, `process`, `require`, `Buffer`, or any host-OS access in
  the JS global scope. Grep the bindings for these names in review;
  the list of exposed globals is fixed in `bindings.rs` and
  documented in `JS_EVALUATION.md`.
- No `fetch`/`XMLHttpRequest`/`WebSocket` in M7 (they need the
  resource loader — M8). A page calling `fetch(...)` gets a
  `ReferenceError` (name does not exist), never a fake success.
- No `eval` restriction in M7 (Boa's `eval` works; CSP is not
  enforced yet — document as a gap, do not claim otherwise).
- No preemption (see spike §3): a looping script blocks the engine;
  document it. Per-script size cap (1 MiB) is the only M7 limit.
- Script errors never crash the engine and never leak Rust internals
  (error messages are JS-level strings).

## Tests (all must pass; do not weaken M1–M6 tests)

- `veyra-js` unit tests: eval (arithmetic, closures, classes,
  template literals, exceptions → `JsError` with message, async/await
  + `queueMicrotask` drained), console capture (all 4 levels, in
  order), timers (fake `Instant`s: timeout fires once, interval
  repeats, clear cancels, callback throw → script error, engine
  alive), bindings (every method above, incl. `querySelector` with a
  combinator selector, `innerHTML` round-trip, `createElement` +
  `appendChild` chain), events (add/remove, capture order
  root→target→bubble, stopPropagation, preventDefault flag,
  `currentTarget` during bubble), script ordering (markers pushed by
  scripts: non-defer in order, then defer in order; a throwing
  script does not stop the next one; module/type-skipped counted).
- `veyra-dom` event tests: capture + stopPropagation + preventDefault
  at the Rust level (no JS involved).
- `veyra-engine-api` tests (`tests/js.rs`): load HTML with an inline
  script that sets `textContent` → DOM changed AND `composite_now()`
  pixels changed; script appends an element → new element painted;
  script registers a click listener + `dispatch_click` → handler
  ran (assert via a DOM change the handler makes); scripts disabled
  → DOM byte-identical to parsed; `js` feature off → same;
  `<script src="...">` → recorded as skipped, NEVER fetched (prove
  it: the test engine uses a counting `HttpClient` that fails the
  test if any fetch is attempted); `<script type="module">` → skipped.
- Fuzz: `veyra js-fuzz [--iterations N] [--seed S]` — random JS
  source strings into `eval` + random DOM-operation sequences via a
  fixed script harness — **release mode, 2,000 iterations, 0 panics**
  (M5/M6 lesson: debug fuzz is slow; the release number is the one
  that counts). Re-run `net-fuzz` 100 (release) + `composite-fuzz`
  100 (release) as regression.
- Benchmarks: extend `veyra bench` with a JS section (release,
  median of 7): `Context` creation, trivial eval, a 1e6-iteration
  loop eval (no JIT — expect slow, report honestly), script run on
  a generated doc (10 inline scripts), DOM mutation batch (100
  `appendChild` + re-render). Real numbers only.

## CLI

- `veyra js <file.html> [--dump-dom] [--no-scripts]` — loads the
  page, runs its inline scripts, prints console output (in order)
  and script errors, then prints the final DOM serialization when
  `--dump-dom` is given. Exit code 0 even when scripts throw (the
  errors are printed, not fatal); exit 1 only on load/parse failure.
- `veyra js-eval "<expr>"` — evaluates in an empty (no-DOM) runtime
  and prints the result (`JsValue` debug format).
- `veyra js-fuzz [--iterations N] [--seed S]`.

## Docs to update (in the same work)

- New `docs/JS_EVALUATION.md`: spike outcome (Boa version, embedding
  API names actually present, interrupt-mechanism finding, Context
  creation + trivial eval timings), coverage table, test/fuzz/bench
  numbers, the engine-agnosticism honesty note, known gaps (no
  preemption, no fetch/XHR/WebSocket, no `load`/`DOMContentLoaded`,
  no `style` object, no modules, no alert, `location` read-only).
- `docs/ARCHITECTURE.md`: JS layer, runtime lifecycle, timer driving,
  invalidation on DOM mutation.
- `docs/ROADMAP.md`: Phase 4 M7 checked with date + numbers; M8
  (resource loader) named as the next milestone with its scope
  (external `<script src>`, external CSS, images, `fetch`).
- `docs/COMPATIBILITY.md`: JavaScript → Partial with the exact
  bindings list; `load`/`DOMContentLoaded` listed as missing.
- `docs/ENGINE_DECISIONS.md`: append §16 (Boa version actually
  used, trait-vs-concrete-bindings decision, event.rs capture +
  stopPropagation, script queue ordering, no-preemption).
- `docs/BENCHMARKS.md`: JS bench numbers (real only).
- `README.md`: M7 status line.

## Verification before reporting

`cargo build` (zero warnings), `cargo test` (all green, old 242 + new),
`cargo test --no-default-features -p veyra-engine-api -p veyra-js`
(scripts inert, tests green),
`cargo test --features real-text -p veyra-paint` (still green),
`veyra js-fuzz --iterations 2000` (**release**), `veyra bench`
(release, JS section), `veyra js` smoke on a hand-written page
(script mutates the DOM + registers a click handler + logs to
console; verify console output, final DOM, and a PNG from
`veyra composite` showing the mutation). Report ONLY measured
numbers. If something is not implemented, say so in the docs and the
final message — never claim it.
