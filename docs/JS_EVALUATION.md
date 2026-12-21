# JavaScript Evaluation (Milestone 7, 2026-11-07)

Boa as the JS runtime, integrated into Veyra Core: inline scripts run
on load, DOM bindings project the parsed document into JS, mutations
re-render to pixels, and events dispatch through a unified walk.
This document records the spike outcome verbatim, what was built,
what was measured, every deviation from `docs/M7_PLAN.md`, and every
gap that is still open. Nothing here is claimed beyond what a test
or a measurement proves.

## 1. Spike outcome — Boa 0.22.0 on rustc 1.99.1

Scratch crate `~/boa-spike` (kept outside the repo). Resolved and
built cleanly on rustc 1.99.1: **boa_engine 0.22.0** (boa_ast /
boa_gc / boa_interner / boa_macros / boa_parser / boa_string
0.22.0). Timings (release, median of 7, warmed context):

| Measurement | Result |
| --- | --- |
| `Context` creation | **799 µs** |
| Trivial eval (`1+2`) | **8 µs** |

The M7 bench (fresh runtime per timed run, through the
`BoaRuntime` wrapper) measures context-create **0.80 ms** and
trivial-eval **30.59 µs** — same order, the difference is wrapper
overhead (`boa_to_host`, staging drain) plus first-eval costs in a
fresh context. Both numbers are real; the methodology differs.

### Embedding API actually present in boa_engine 0.22.0

Verified against the crate source in
`~/.cargo/registry/src/index.crates.io-*/boa_engine-0.22.0/`:

- `Context::eval(Source)`, `Context::run_jobs() -> JsResult<()>`,
  `Context::enqueue_job(Job)`, `GenericJob::new(f, realm)`,
  `TimeoutJob` / `IntervalJob` exist; `Source::from_bytes(..)
  .with_path(&Path)`.
- `NativeFunction::from_fn_ptr` and `unsafe from_closure`
  (closures stored as `Gc<dyn TraceableClosure>`; only the
  `captures: T` are traced, the closure `f` itself is NOT —
  captures must contain no GC-managed values).
- `register_global_builtin_callable(js_string!, n, f)`,
  `register_global_property`, `JsObject::with_object_proto`,
  `from_proto_and_data`, `downcast_ref::<T>()`,
  `define_property_or_throw`, `PropertyDescriptor::builder()
  .get().set().value().writable()`, `JsObject::set/get`,
  `delete_property_or_throw`.
- `JsValue::as_object/is_callable/as_number/as_string/as_boolean/
  to_string(ctx)`, `JsString::to_std_string() -> Result<String,
  FromUtf16Error>` and `to_std_string_lossy()`.
- `JsObject::from_proto_and_data<O, T: NativeObject>` where
  `NativeObject: Any + Trace + JsData` (blanket impl; `JsData` has
  a default `internal_methods` impl, so an empty impl works).
- `ObjectInitializer::new(ctx)` / `with_native_data_and_proto`
  / `.function(...)` / `.property(...)` / `.accessor(...)` /
  `.build()`; `FunctionObjectBuilder::new(realm, native_fn)
  .name(..).length(..).build() -> JsFunction`;
  `JsFunction::from_object(JsObject) -> Option<JsFunction>`.
- `JsArray` is **private** at `boa_engine::object::JsArray` (the
  re-export there is `pub(crate)`); the public path is
  `boa_engine::object::builtins::JsArray`. Same for `JsFunction`
  (`boa_engine::object::builtins::JsFunction`). `JsArray::from_iter
  (iter, ctx) -> JsArray`.
- `JsError::to_string()` is readable with position, e.g.
  `Error: boom msg (unknown at:1:7)` — but the position lives only
  inside the message string; `JsError.line` is therefore always
  `None` in M7 (no parsing of the message).
- `JsObject::equals(lhs, rhs)` is pointer equality.
- `Module::parse` works; module *loading* needs a `ModuleLoader`
  (M7 skips modules; **M10 wires it** — see
  `docs/MODULE_EVALUATION.md`: URL-based `VeyraModuleLoader`,
  `load_link_evaluate`, `Module::parse` + `load()` + `link()`
  separately for `$DONOTEVALUATE`/negative tests).
- `boa_engine::gc` re-exports `boa_gc` (`Trace`, `Finalize`,
  `custom_trace`); the prelude re-exports `Context`, `JsError`,
  `JsNativeError`, `JsData`, `JsObject`, `NativeObject`,
  `JsString`, `JsValue`, `Source`, `NativeFunction`, `Module`,
  `Script`.

### Interrupt / timeout mechanism: NONE EXISTS

Grep for `interrupt` across the whole `boa_engine` 0.22 crate
returns **0 hits**. There is no fuel, no timeout, no preemption
API. A looping script blocks the engine; only the per-script size
cap (1 MiB default, configurable via
`Engine::set_max_script_bytes`) applies. This is documented as a
gap, never faked — and the fuzzer fragments are deliberately
bounded (no unbounded loops, no recursion) for the same reason.

### `queueMicrotask` is NOT defined in Boa 0.22's default `Context`

Calling it in the spike produced a `ReferenceError`. M7 provides
it as a native function (via `GenericJob`).

### GC hazard — the critical design finding

`boa_gc` collects automatically when allocated bytes exceed a
threshold (starts 1 MiB, grows — see §7). The heap is a
**thread-local singleton** (`BOA_GC: RefCell<BoaGc>` in
`boa_gc-0.22.0/src/lib.rs`), shared by every `Gc` value on the
thread — it is NOT per-`Context`. Rust-held `JsValue`s not
reachable from JS roots CAN be collected. There is NO public
`add_to_kept_objects` API (only `clear_kept_objects` is public;
`kept_alive` is `pub(crate)`).

Design consequence (implemented): `HostState` holds NO
`JsValue`/`JsObject`/Gc values except clones of objects reachable
from the JS global; timer callbacks and event listeners live ONLY
as properties of a `__veyra_refs` object rooted at the global
object (GC-reachable), with Rust keeping only numeric ref ids
(u64); native closures capture only `Rc<RefCell<HostState>>` with
plain Rust data via `unsafe NativeFunction::from_closure` (sound
only because captures contain no GC-managed values — each use
carries a SAFETY comment). Short-lived `JsValue`s obtained fresh
from the refs object within a call are fine.

## 2. What was built

New crate `veyra-js` (`crates/veyra-js/`, feature `js` default
ON; `js = ["dep:boa_engine", "dep:boa_gc"]`):

| File | Contents |
| --- | --- |
| `src/lib.rs` | Crate docs (exposed globals fixed list; GC safety rules; engine-seam honesty note); module wiring; re-exports |
| `src/runtime.rs` | `JsValue` enum, `JsObjectId = u64`, `JsError`, `ConsoleLevel`/`ConsoleEntry`, `JsRuntime` trait, `HostState`, `Timer`/`TimerKind`, `ListenerEntry`, `BoaRuntime` (js + stub impls), `DEFAULT_MAX_SCRIPT_BYTES = 1 MiB` |
| `src/bindings.rs` | `NodeData`/`EventData` (`NativeObject`s), prototypes, `install_globals`, all DOM bindings, console, location, timers, `queueMicrotask` |
| `src/events.rs` | `dispatch_js_event` — unified capture → target → bubble walk (JS listeners first, then Rust listeners, per node/phase) |
| `src/executor.rs` | `ScriptEntry`, `SkippedCounts`, `ScriptRunOutcome`, `collect_scripts`, `count_skipped_scripts`, `run_scripts` |

Changed outside the new crate (only what the plan allows):

- `crates/veyra-dom/src/event.rs` (+ `lib.rs` exports): capture
  phase, `stopPropagation()` + `propagation_stopped`,
  `add_event_listener_capture`, `propagation_path`,
  `invoke_listeners` (shared by the JS-aware walk).
- `crates/veyra-style/src/matching.rs` (+ `lib.rs` export):
  `matches_selector_str(node, selector) -> Result<bool, CssError>`
  — full selectors for `querySelector(All)`, not the
  `query_selector_all_simple` subset.
- `crates/veyra-engine-api/src/lib.rs` + `Cargo.toml`: `Engine`
  owns `js_runtime: Option<BoaRuntime>`, `scripts_enabled`,
  `max_script_bytes`, `scripts_run`, `js_setup_errors`;
  `setup_js` / `run_scripts` / `note_dom_mutation` / `after_js` /
  `tick_js` / `dispatch_event` / `dispatch_click` /
  `script_errors` / `console_logs` / `set_scripts_enabled` /
  `scripts_enabled` / `set_max_script_bytes` /
  `max_script_bytes` / `set_http_client` (added for the
  counting-client test); `load_html`/`navigate` run scripts
  automatically. Feature `js = ["veyra-js/js"]`, default ON,
  `veyra-js` dep with `default-features = false` (M6
  split-brain pattern).
- `crates/veyra-cli/`: `Cargo.toml` (same pattern), `main.rs`
  (`js` / `js-eval` / `js-fuzz` arms), new `js_fuzz.rs`,
  `bench.rs` JS section.
- Tests: `crates/veyra-engine-api/tests/js.rs` (8),
  `tests/fixtures/js-smoke.html`.
- Docs: this file, `ARCHITECTURE.md` (§3.18–3.20, §4, §5, §6),
  `ROADMAP.md` (M7 done, M8 named), `COMPATIBILITY.md`
  (JavaScript → Partial, DOM row), `ENGINE_DECISIONS.md` (§16),
  `BENCHMARKS.md` (JS section), `README.md` (M7 status line).

## 3. Coverage — what the bindings actually expose

Exposed globals (fixed list; anything else is a `ReferenceError`):

`window` (= the global object itself), `document`, `console`
(`log`/`info`/`warn`/`error`, args stringified + joined with a
space), read-only `location` (`{href}` only),
`setTimeout`/`setInterval`/`clearTimeout`/`clearInterval`,
`queueMicrotask` (native; absent from Boa 0.22 by default).

**M35 update: `requestAnimationFrame` / `cancelAnimationFrame`
+ `performance` EXIST now** — rAF callbacks queue in
`HostState` and drain in `BoaRuntime::tick` after timers
(snapshot semantics: registrations during a drain fire on
the NEXT tick; argument = `performance.now()` timestamp;
ids numeric from 1; non-function → `TypeError`; cancel of
an unknown id = no-op; throwing callback = script error,
other callbacks still run; no new thread, no cadence
change). `performance.now()` = ms since a time origin
captured ONCE at `HostState` creation + `timeOrigin`
(epoch ms). A promise awaiting a tick-driven callback
with no delay (rAF, already-due timer) now settles inside
one `evaluate`/`callFunctionOn` (tick-pump in
`await_promise_value` — see `docs/RAF_RECT_EVALUATION.md`
§2.2); a promise waiting on a FUTURE timer or a fetch
still errors "promise did not settle". **M35 update:
`Element.getBoundingClientRect()` EXISTS now** — plain
object `{x, y, width, height, top, left, right, bottom}`
(NOT a `DOMRect`); border box in CSS px,
viewport-relative; inline = union of line fragments; no
layout box = all zeros; bare runtime (no layout hook) =
`TypeError`, never fake zeros. Deviations (§2.3 plan):
a script mutating the DOM then reading the rect WITHIN
the same evaluate gets the pre-mutation box (layout
re-runs only before an evaluate); scripts on load see
rects of zero (`load_html` does not lay out before
`run_scripts`).

`document`: `documentElement`/`head`/`body`/`title` (get/set;
setting `title` creates `<title>` in `<head>`, creating `<head>`
first when missing), `getElementById`/`getElementsByTagName`/
`getElementsByClassName`/`querySelector`/`querySelectorAll`,
`createElement` (lowercased tag; invalid name → `TypeError`)/
`createTextNode`/`createComment`.

Nodes: `nodeType`/`nodeName`/`parentNode`/`parentElement`/
`childNodes`/`children`, `tagName`/`id`/`className`/`textContent`/
`innerHTML` (get/set; the setter parses a fragment for elements
only, other kinds ignore), `get/set/remove/hasAttribute`,
`appendChild`/`removeChild`/`insertBefore`/`replaceChild`,
`addEventListener`/`removeEventListener` (identity = object
identity via `JsObject::equals`), `click()`.

`Event`: `type`/`target`/`currentTarget`/`bubbles`/`cancelable`/
`defaultPrevented`, `preventDefault()` (only when cancelable),
`stopPropagation()`.

Timers: non-function argument → `TypeError`; delay NaN/negative
→ 0; clamped to 24 h (avoids `Instant + Duration` overflow);
0 ms interval clamped to 1 ms (a 0 ms interval rescheduled to
`now` would fire forever in one tick). Driven by the caller via
`tick(now: Instant)` — no threads, no sleeping.

Script execution: inline classic scripts only, in run order
(non-defer → defer → async, each in document order; a script
with both `defer` and `async` is async). `type=module` and other
non-classic types are SKIPPED and counted; external `<script src>`
is SKIPPED and counted, never fetched. **M10 update: modules are
no longer skipped** — `<script type=module>` (inline + external)
runs as a deferred entry (classic non-defer → modules in document
order → classic defer → classic async); see
`docs/MODULE_EVALUATION.md` for the loader, queue order,
same-origin rule, and the Test262 subset result (581/582 =
99.8%). Other non-classic types are still skipped and counted.
A throwing script is
recorded as a `JsError` and does NOT stop later scripts.
Per-script size cap 1 MiB default (configurable): over-cap scripts
are skipped and recorded, never truncated. Microtask jobs are
drained after each script.

Event types wired: `click`, `input`, `submit`. No `load` /
`DOMContentLoaded` events yet — pages listening for them silently
never fire.

## 4. Test results

`cargo test` (default features, debug): **280/280 green**
(baseline 242 + 38 new). `cargo build` zero warnings (default and
`--no-default-features`).

**M10 update (2026-11-07):** `veyra-js` unit is now **56/56**
(was 26/26 in M7 — the M7 table below is the historical record,
not the current count); engine integration gained
`tests/modules.rs` **11/11**; the Test262
`test/language/module-code/` subset runs **581/582 = 99.8%**
(floor 0.99). Full numbers in `docs/MODULE_EVALUATION.md` §4–§6.

| Suite | Result |
| --- | --- |
| `veyra-js` unit (default) | 26/26 |
| `veyra-js` stub (no-default-features) | 3/3 |
| `veyra-engine-api/tests/js.rs` (default) | 8/8 |
| `veyra-engine-api/tests/js.rs` (no-default-features) | 3/3 (the 2 feature-independent tests + the no-`js` inertness test; the 6 js-dependent tests are `#[cfg(feature = "js")]`) |
| `veyra-dom` (incl. 3 new event tests) | 13/13 |
| `veyra-style` (incl. 1 new selector test) | 19/19 |
| `veyra-paint` `--features real-text` | 37/37 |
| Full workspace | 280/280 (incl. WPT tree-construction 1,316/1,692 = 77.8%, gate 0.77 untouched) |

Integration tests prove, not just assert: a script setting
`textContent` changes `composite_now()` pixels vs the
scripts-disabled control; a script-appended element is painted
(red pixels at the appended div); a script-registered click
listener fires through `Engine::dispatch_click`; scripts disabled
leaves the DOM byte-identical to `parse_document`; a throwing
script does not stop later scripts; `run_scripts` is idempotent
per document load; external `<script src>` is never fetched
(counting `HttpClient`, zero attempts — then the client is proven
wired by a direct fetch that increments the counter); module and
non-classic scripts are skipped and counted.

## 5. Fuzz results

`veyra js-fuzz --iterations 2000` (release binary):
**0 panics / 4,000 iterations** (2,000 random JS expressions
into `eval` + 2,000 random DOM-operation scripts on a harness
document), 12.97 s wall. Slowest iteration 1,120,230 µs (#1703,
part b) — a `boa_gc` full-collection sweep, not the script: see
§7. Slow iterations (>100 ms) are printed with their source by
the fuzzer (permanent instrumentation, added when the first run
showed a 1.52 s outlier).

**M10 update (2026-11-07):** `veyra js-fuzz --iterations 2000`
(release) is now **0 panics / 6,000 iterations** — part (c) adds
2,000 random module sources into `eval_module` with a canned
in-memory hook (imports, cycles, bare/cross-origin specifiers,
TLA, dynamic `import()`, `import.meta`). Slowest iteration
1,317,634 µs (#1128, part c) — the same `boa_gc` sweep, not the
module. Numbers in `docs/MODULE_EVALUATION.md` §5.

Regression (release, same binary): `net-fuzz --iterations 100` —
0 panics, slowest 2,614 µs (#23); `composite-fuzz --iterations
100` — 0 panics, slowest 262,708 µs (#51).

## 6. Benchmarks (release, median of 7)

| Bench | Result |
| --- | --- |
| `js` context-create | **0.80 ms** |
| `js` trivial-eval (`1+2`, fresh runtime) | **30.59 µs** |
| `js` loop-1e6 (no JIT) | **245.28 ms** |
| `js` scripts-10 (load + run, 10 inline scripts) | **1.96 ms** |
| `js` mutate-100 (100 `appendChild` + `composite_now`) | **81.28 ms** |

Full numbers in `docs/BENCHMARKS.md`. Non-JS sections were
re-run in the same session and differ from the M6 table (e.g.
style-compute 208 ms vs 107 ms) — the doc already records that
numbers vary run to run on the shared sandbox VM; the M6 table
was left untouched and only the JS section was added.

**M10 update (2026-11-07):** module benches (release, median
of 7, local server): graph-10 4.14 ms, module-tla 1.54 ms,
page-module 2.89 ms vs page-classic 2.65 ms. Numbers in
`docs/MODULE_EVALUATION.md` §5 and `docs/BENCHMARKS.md`.

## 7. GC sweep finding (verified in `boa_gc` 0.22 source)

The fuzz's slow iterations (100 ms → 1.12 s, growing with
iteration count, hitting trivial expressions like `Boolean(0)`
and `-Infinity`) are full `boa_gc` collections. Mechanism,
verified in `boa_gc-0.22.0/src/lib.rs`:

- `BOA_GC` is a thread-local singleton; the heap is shared by
  every `Gc` value on the thread, NOT per-`Context`.
- `bytes_allocated` accumulates across `Context`s. When it
  exceeds `threshold` (starts 1,048,576 bytes), `Collector::
  collect` runs a full mark → finalize → mark → sweep over the
  whole heap. Dropped `Context`s leave garbage that is only
  reclaimed by these sweeps.
- After a collection, if live bytes are still above 70% of the
  threshold, the threshold grows (`bytes_allocated / 70 * 100`).
  Collections therefore get rarer but each one scans a bigger
  heap — exactly the observed pattern (slow iterations at
  increasing intervals, increasing cost, deterministic indices
  for the same seed).
- There is no public API to force a collection or tune the
  threshold (`TODO: Add a configure later` in the source).

Consequence for Veyra: the engine (one long-lived `Context` per
document) is unaffected in practice — collections happen during
normal allocation. But any harness that creates many short-lived
`Context`s in one process (fuzzers, benches, test suites) pays
progressively slower full sweeps; per-iteration timings in such
harnesses are polluted by them. The fuzzer reports the slowest
iteration honestly rather than hiding it.

## 8. Deviations from `docs/M7_PLAN.md`

Recorded here, not silently changed:

1. **`Engine::note_dom_mutation()` vs bindings.** The plan says
   bindings must call the one invalidation point. Bindings cannot
   call `Engine` directly (borrow: `Engine::run_scripts` already
   holds `&mut Engine` while JS runs). Resolution: bindings set
   `HostState.mutated`; `Engine` polls `runtime.take_mutated()`
   after every JS entry point (`run_scripts`, `tick_js`,
   `dispatch_event`) and calls the single public
   `Engine::note_dom_mutation()` (which calls
   `mark_styles_dirty()`) itself. Same observable behavior, one
   invalidation point.
2. **`ScriptRunOutcome.skipped_external` (additive field).** The
   plan's struct has no slot for external `<script src>` (never
   fetched). Added the field; filled by `Engine::run_scripts`
   from `count_skipped_scripts`.
3. **`count_skipped_scripts(doc) -> SkippedCounts` (additive
   helper).** The plan's `collect_scripts` signature (`->
   Vec<ScriptEntry>`) cannot carry skip counts and `ScriptEntry`
   has no `type`/`src` field, so `run_scripts` cannot count
   skipped modules/types/external from the `Vec`. Counting is
   factored into this helper; plan signatures stay exact.
4. **Console/script-error staging buffers.** Required by Rust
   borrow rules (`&[T]` from a `RefCell` cannot be returned from
   `&self`); native functions append to staging buffers in
   `HostState`; every public entry point that can run JS drains
   them into `BoaRuntime`'s owned vecs before returning.
5. **`querySelector(All)` parses the selector once per
   candidate** (O(n) parses) — known M7 inefficiency;
   correctness first. (A single-parse API would need a further
   `veyra-style` extension.)
6. **Argument conversion simplified:** missing argument → `""`
   (WebIDL would give `"undefined"`); JS strings via
   `to_std_string_lossy` (lone surrogates → U+FFFD).
7. **Listener order:** JS listeners run before Rust listeners
   per node/phase (not global registration-order interleaving
   across the two stores); within each store order is exact.
8. **`JsError.line` always `None`:** Boa 0.22 surfaces position
   only inside the message string; M7 does not parse it out.
9. **Timer clamps:** delay clamped to 24 h (avoids `Instant +
   Duration` overflow); 0 ms interval clamped to 1 ms (a 0 ms
   interval rescheduled to `now` would fire forever in one
   tick).
10. **Eval object results get fresh opaque ids** (stored in
    `__veyra_refs`), not identity-preserving handles.
11. **`__veyra_refs` is visible to page code** via
    `Object.getOwnPropertyNames` (non-enumerable/non-writable/
    non-configurable, so it cannot be reassigned/deleted; a page
    can only break its own wrappers by poking it). Hardening
    note for later.
12. **`queueMicrotask` provided as a native** (absent from Boa
    0.22 default `Context`).
13. **Feature named `js`** in `veyra-js` (plan's architecture
    diagram), not `boa`.
14. **`collect_scripts` returns run order, not document order.**
    The plan's ordering rules are about execution; the test
    contract expects the returned `Vec` in run order (plain →
    defer → async, each in document order) and `run_scripts`
    stable-groups the same way. The `order` field keeps the
    original document position.
15. **`Engine::set_http_client` (additive).** Needed for the
    counting-client proof that `<script src>` is never fetched.
16. **`veyra js-eval` exits 1 when the expression throws**
    (the plan is silent on the exit code; `veyra js` exits 0
    even when scripts throw, per plan).
17. **(M24) `passive` is parsed and stored, NOT enforced.**
    A passive listener calling `preventDefault` still sets
    `default_prevented`. The gate uses `passive: false`, so no
    gate observes enforcement; enforcing it would mean
    changing `run_phase` + `EventState` for a flag nothing
    tests yet.
18. **(M24) `InvalidStateError` is a `TypeError` carrying the
    name in its message** (`"InvalidStateError: Event is
    already being dispatched"`). Boa 0.22 has no DOMException
    type (its native errors are only Error/TypeError/
    RangeError/ReferenceError/SyntaxError/EvalError/URIError/
    AggregateError); the message is what tests assert on.
19. **(M24) `CustomEvent` `detail: undefined` reads as
    `null`.** Boa 0.22 exposes no `has_property` on
    `JsObject`, so an absent `detail` member and an explicit
    `undefined` cannot be told apart; both become `null`
    (absent is the spec default).
20. **(M24) Constructor "called without `new`" is detected
    via `this` = `new.target`.** Boa 0.22 calls a native
    constructor with `this` = the constructor function itself
    (`native_function_construct`: `function.call(&new_target,
    ...)`); a plain call has `this` = the global object
    (sloppy) or `undefined` (strict), neither a function.
    The earlier prototype-chain idea is wrong for Boa (`this`
    is never the new instance) — found by a smoke test, fixed
    by reading the Boa source. Residual hole:
    `Event.call(fn, ...)` with a function `this` slips
    through (no `new.target` reaches the closure).
    Pre-existing and NOT changed: the `MutationObserver` and
    `URL` constructors do not check at all (verified: both
    succeed without `new`).

## 9. Known gaps (not implemented — say so, don't claim otherwise)

- No preemption / timeout / fuel (Boa 0.22 has none). A looping
  script blocks the engine.
- **M10 update: modules EXIST now** (`<script type=module>`
  inline + external, `import`/`export`, cycles, re-exports,
  top-level await, dynamic `import()`, `import.meta.url`;
  same-origin only, no import maps, no JSON/CSS modules, no
  `import.meta.resolve`). Test262 module-code subset 581/582 =
  99.8% — see `docs/MODULE_EVALUATION.md`. The one known
  failure is a Boa 0.22 bug (`export default` anonymous class
  with a static `name` method).
- No external `<script src>` (skipped + counted, never fetched — M8 resource
  loader), no `fetch` / `XMLHttpRequest` / `WebSocket` /
  `localStorage` / `sessionStorage` / `navigator` / `history` /
  `alert` (all `ReferenceError`), no `style` object, no
  `document.write`, no `load` / `DOMContentLoaded` events, no
  `stopImmediatePropagation`, no Shadow DOM, no `remove()` method
  (use `removeChild`), no canvas.
- **M23 update: `MutationObserver` EXISTS now** (observe /
  disconnect / takeRecords, childList/attributes/characterData/
  subtree/attributeOldValue/characterDataOldValue/attributeFilter,
  record merging, transient observers, microtask delivery via
  GenericJob — see `docs/MUTATION_EVALUATION.md`). Plus
  `CharacterData.data` getter+setter pada text node saja.
- **M24 update: window EventTarget EXISTS now**
  (`window.addEventListener` / `removeEventListener` /
  `dispatchEvent`, konstruktor `Event` / `CustomEvent` dengan
  `detail`, window di capture PALING AWAL + bubble PALING AKHIR
  — see `docs/WINDOW_EVENTS_EVALUATION.md`). Playwright
  `page.screenshot()` masih gagal, tapi BUKAN karena
  MutationObserver ATAU `window.addEventListener` lagi — gap
  berikutnya: `Page.getLayoutMetrics` (CDP, Gate 1 M24:
  `Protocol error (Page.getLayoutMetrics): Method not found`).
- **M28 update: `Node.prototype.dispatchEvent` EXISTS now**
  (element + document — document mewarisi lewat rantai
  proto ke node proto; walk propagasi yang sama dengan
  `dispatch_js_event`, satu loop, `finish` meng-clear
  `dispatching` — see `docs/NODE_DISPATCH_EVALUATION.md`).
  Koreksi atribusi M27: lemparan pertama Gate 1 M27 adalah
  `document.dispatchEvent(resetEvent)`, BUKAN
  `element.dispatchEvent(markEvent)` (keduanya `undefined`
  saat itu; badan `markTargetElements` memanggil document
  dulu). Gate 1 Playwright DOM kini gagal di gap
  berikutnya: konstruktor global `Node` tidak
  didefinisikan (`ReferenceError: Node is not defined`,
  `previewNode` memakai `Node.TEXT_NODE` /
  `Node.ELEMENT_NODE`).
- **M29 update: konstruktor global `Node` EXISTS now**
  (12 konstanta statik 1–12, `Node.prototype` = objek
  `node_proto` yang sama — `instanceof Node` jalan untuk
  elemen/document/text/comment; `new Node()` dan `Node()`
  throw TypeError `"Illegal constructor"` — see
  `docs/NODE_GLOBAL_EVALUATION.md`). Plus accessor
  traversal yang dibaca jalur Gate 1: `nodeValue`
  (text/comment → data, lainnya `null`, setter no-op
  diam), `firstChild` / `lastChild` / `nextSibling` /
  `previousSibling`, `ownerDocument` (document → `null`),
  `attributes` (snapshot NamedNodeMap-minimal: `length`,
  indeks `[i]` → `{name, value}`, `getNamedItem`).
  Koreksi plan §2.1.3: proto LANGSUNG elemen adalah
  `element_proto`, bukan `node_proto` — identitas
  `Node.prototype` dibuktikan lewat text node (langsung)
  + double-hop elemen. Gate 1 Playwright DOM kini
  melewati `Node` — `$` mengembalikan handle — tapi
  **hang di `textContent()`**: CDP `Runtime.callFunctionOn`
  Veyra mengabaikan `returnByValue: true` untuk hasil
  objek (selalu `{type:'object', objectId}` tanpa `value`),
  sementara driver Playwright membaca `remoteObject.value`
  → `undefined` → `continuePolling` selamanya. Itu gap
  protokol CDP (kandidat M30), bukan engine JS.
- **M33 update: `Node.isConnected` EXISTS now** (read-only
  accessor di node prototype — parent-chain walk sampai
  `Document`; detached → `false`, dibuktikan 3 tes
  `false`; `removeChild` sudah ada jadi tes
  append-lalu-lepas tidak butuh API baru — see
  `docs/NODE_IS_CONNECTED_EVALUATION.md`). Gate 1
  Playwright DOM kini melewati `waitForSelector` DAN
  `locator textContent` — lalu gagal di `boundingBox`
  (bukan miss M33: `DOM.getBoxModel` dipanggil dengan
  objectId yang sudah di-release driver sendiri karena
  `DOM.resolveNode` Veyra mengembalikan id stabil per node
  — kandidat M34). Koreksi audit: `Frame.waitForSelector`
  tidak mengecek "stable" dan `locator.textContent()`
  tidak lewat `elementText()` — `requestAnimationFrame` /
  `performance` / `getBoundingClientRect()` yang masih
  `undefined` adalah blocker jalur action, bukan
  `waitForSelector`.
- **M35 update: `requestAnimationFrame` /
  `cancelAnimationFrame` + `performance` +
  `Element.getBoundingClientRect()` EXISTS now** (rAF
  di-drain `tick` setelah timer, snapshot semantics,
  timestamp = `performance.now()`; `performance.now()` +
  `timeOrigin`, origin ditangkap sekali saat `HostState`
  dibuat; `getBoundingClientRect()` plain object — border
  box, inline = union fragment, tanpa layout box = semua
  nol, runtime telanjang = `TypeError` — see
  `docs/RAF_RECT_EVALUATION.md`). Plus tick-pump di
  `await_promise_value`: promise yang menunggu rAF /
  timer yang sudah jatuh tempo kini settle di dalam SATU
  `evaluate`/`callFunctionOn` (tanpa ini Gate 1 stability
  deadlock by construction); promise yang menunggu timer
  MASA DEPAN / fetch tetap error "promise did not settle".
  Gate 1 Playwright stability kini gagal BUKAN di ketiganya
  — melainkan di `Element.matches()` / `closest()`
  (yang saat itu `undefined` — kandidat M36).
- **M36 update: `Element.matches()` + `Element.closest()`
  EXISTS now** — satu panggilan ke engine selector yang
  sama dipakai `querySelector` (`matches_selector_str`,
  bindings.rs:73/:695); selector tidak valid =
  `SyntaxError`, bukan `false` diam-diam; argumen bukan
  string = `TypeError`; `closest` jalan naik
  `parentElement` dari diri sendiri, pertama cocok menang
  atau `null`. Tidak ada perubahan engine selector yang
  dibutuhkan: semua selector `retarget` (comma list,
  `[attr]`, `[attr=value]`, tag case-insensitive) SUDAH
  ditangani — dibuktikan 8 tes baru
  `crates/veyra-js/tests/matches_closest.rs` (termasuk
  semua string selector `retarget` verbatim) + Gate 2
  raw-CDP `cdp-matches-closest.mjs`. **Gate 1 Playwright
  stability HIJAU pertama kali** (`playwright-stable.mjs`,
  `{"ok":true}`, exit 0). See
  `docs/MATCHES_CLOSEST_EVALUATION.md`.
- **M37 update: `MouseEvent` + `window.getComputedStyle`
  + `document.defaultView` + `Element.checkVisibility` +
  `document.elementFromPoint` / `elementsFromPoint` +
  CDP `Input.dispatchMouseEvent` — full click EXISTS
  now.** `MouseEvent` = constructor + prototype di atas
  `Event.prototype` (`detail` NUMBER, bukan `CustomEvent`;
  `screenX`/`screenY` default = client; tanpa `new` =
  `TypeError`; `isTrusted` TIDAK PERNAH di-fake —
  interceptor driver mengabaikan event untrusted dan
  `stop()` mengembalikan `"done"`). `getComputedStyle` =
  SNAPSHOT (bukan live) lewat `StyleHook`
  (`Option<Rc<ComputedStyle>>`); tujuh props camelCase
  yang dibaca driver + `getPropertyValue` (kebab-case);
  pseudo non-kosong = deklarasi kosong; non-Element =
  `TypeError`; props yang tidak dimodelkan jujur `""`
  (`cursor`); `color` initial `"#000000"`, bukan `""`.
  `defaultView` = getter read-only, objek yang sama
  dengan `window`. `checkVisibility` jalan naik
  self + ancestor lewat style hook (default:
  `display: none`; `checkVisibilityCSS` tambah
  `visibility`; `checkOpacity` tambah `opacity: 0`).
  `elementFromPoint` / `elementsFromPoint` via
  `HitTestHook` (engine `dom::hit_test` atas geometry map
  M35 — terdalam menang, tie → terakhir dalam urutan
  dokumen; koordinat non-finite → `null` / `[]`).
  `Engine::dispatch_mouse_event` (`Moved` → `mousemove`;
  `Pressed` → `mousedown`; `Released` → `mouseup` +
  `click` + `dblclick` bila `clickCount >= 2`; titik
  kosong = no event). Deviasi tercatat: snapshot map
  ganti "pasang `computed_style_for` langsung sebagai
  hook" (tidak bisa diimplementasikan apa adanya —
  `&mut self`); `init_number` diperbaiki (absent /
  `undefined` / `null` → default, bukan `NaN`);
  detached node → initial values. 27 tes Rust baru
  (10 `mouse_event` + 8 `computed_style` + 5
  `element_from_point` + 4 `hit_test`) + 7 tes devtools
  + Gate 2 raw-CDP `cdp-input-mouse.mjs`. **Gate 1
  Playwright click HIJAU pertama kali**
  (`playwright-click.mjs`, `{"ok":true}`, exit 0 —
  `locator.click()` → 1, `mouse.click()` → 2,
  `dblclick()` → 4, `inner.click()` → 5, `hover()` OK,
  disabled throw "not enabled", hidden throw
  "not visible"). See `docs/CLICK_EVALUATION.md`.
- **M38 update: focus model + input value model +
  `KeyboardEvent` + `InputEvent` + engine editing +
  CDP `Input.dispatchKeyEvent` / `Input.insertText` —
  keyboard `fill` / `type` / `press` EXISTS now.**
  `document.activeElement` (node terfokus atau `<body>`
  bila `None`), `document.hasFocus()` (selalu `true` —
  single-window), `Node.getRootNode()` (ancestor
  teratas; `composed` diterima-diabaikan, tanpa shadow
  DOM), `HTMLElement.focus()` / `blur()` (hanya
  `input`/`textarea`/`select`/`button`, `<a href>`,
  `tabindex`, `contenteditable`; `disabled` tidak pernah
  bisa fokus; fokus ulang = no-op TANPA re-dispatch;
  urutan unfocus `change` → `focusout` → `blur`).
  `change` menyala saat blur bila nilai berubah sejak
  fokus (perilaku Chrome, via `value_at_focus`) — driver
  TIDAK PERNAH dispatch `change` sendiri di jalur fill.
  Input value model per node-pointer (`value`,
  `selection_start/end`, `anchor` internal,
  `default_value`, `value_at_focus`): `value` get/set
  (set TIDAK dispatch event, caret ke akhir,
  `type=number` + non-numerik → `""`); `type` lowercased,
  default `"text"`; `defaultValue`;
  `selectionStart`/`selectionEnd` get/set dengan clamp,
  `selectionStart > selectionEnd` → collapse ke nilai
  itu; `setSelectionRange`, `select()`. Caret = indeks
  CHAR, bukan UTF-16 (beda untuk karakter astral).
  `KeyboardEvent` / `InputEvent` = constructor +
  prototype di atas `Event.prototype` (TANPA `UIEvent`;
  `key`/`code`/`keyCode`/`charCode`/`which`/`location`/
  `repeat`/modifier keys/`getModifierState`;
  `data`/`inputType`/`isComposing` selalu `false`;
  tanpa `new` = `TypeError`). `BoaRuntime::insert_text`
  (`beforeinput` cancelable → ganti seleksi → `input`;
  tanpa target editable = no-op) +
  `BoaRuntime::dispatch_key_event` (keydown → keypress
  → beforeinput → insert → `input`; Enter di textarea =
  `insertLineBreak` + `"\n"`, di input satu-baris =
  tanpa insert; Backspace/Delete; panah; `keydown` yang
  dicegah menekan keypress + edit; TANPA traversal
  fokus, TANPA submit form). Deviasi tercatat:
  `hasFocus()` + `getRootNode()` TIDAK ADA di plan §3.1
  tapi WAJIB karena jalur `focusNode` driver
  (`_activelyFocused` membaca keduanya); `change`-on-blur
  adalah ekstensi §3.1 yang dibutuhkan ekspektasi Gate 1
  plan sendiri; `select()`/`setSelectionRange` bekerja
  di `type=number` (Chrome throw — dibutuhkan driver
  `selectText`); value setter di non-input/textarea =
  silent no-op (Chrome membuat own property);
  `select()`/`setSelectionRange` di non-input/textarea
  throw `TypeError` (Chrome: `InvalidStateError`).
  42 tes Rust baru (8 `keyboard_event` + 11 `focus` + 8
  `input_value` + 1 `computed_style` + 14 `keyboard`
  engine-api) + 7 tes devtools + Gate 2 raw-CDP `cdp-input-keyboard.mjs`.
  **Gate 1 Playwright keyboard HIJAU pertama kali**
  (`playwright-keyboard.mjs`, `{"ok":true}`, exit 0 —
  `fill` → `"Elfan"`, `type('!')` → `"!Elfan"` (caret di
  0 per driver `focusNode`, BUKAN append), ArrowRight ×2
  + Backspace → `"!Efan"`, disabled throw "not enabled",
  readonly throw "not editable", bare `<button>`
  `boundingBox()` = 200×100 di (0,0) — bukti perbaikan
  UA sheet lewat driver). See
  `docs/KEYBOARD_EVALUATION.md`. Masih missing:
  `isContentEditable` (fill/type contenteditable throw),
  `document.createRange`, `getSelection`, `UIEvent`,
  Enter-submit, Tab-traversal, IME/composition.
  (keduanya `undefined`; driver `retarget()` memanggilnya
  sebelum rect/rAF). Probe polyfill membuktikan keduanya
  SATU-SATUNYA blocker (dengan polyfill, seluruh Gate 1
  hijau). Koreksi audit plan M35 §2.5: `closest` dibutuhkan
  jalur `"stable"` sendiri, bukan hanya `"enabled"`.
  Masih missing: `matches`/`closest` (kandidat M36),
  `getComputedStyle`/`checkVisibility` (harus berpasangan),
  `createRange`, `DOMRect`, global `Element`/`HTML*`.
- `location` is read-only (`{href}`); setting it is a silent
  no-op in sloppy mode (no setter defined).
- `innerHTML` setter parses a fragment for elements only; other
  node kinds ignore it. `textContent` setter replaces children
  with a single text node.
- `eval` is NOT restricted in M7 (Boa's `eval` works; CSP is not
  enforced yet).
- `__veyra_refs` is enumerable via `Object.getOwnPropertyNames`
  (see deviation 11).
- `querySelector(All)` is O(n) selector parses (§8.5).
- The `JsRuntime` trait is the engine seam, not a claim that
  bindings are engine-independent: bindings are written against
  `BoaRuntime` directly (see `crates/veyra-js/src/lib.rs`).
  A future QuickJS swap replaces runtime + bindings together.
- No shell (Android/GTK) — still blocked on SDK/NDK & GTK4 in
  this sandbox. No image decoding. No grid/table layout.
  No RTL/bidi. Style-compute still slow without rule indexing
  (107.53 ms / 204 elements / 800 rules, M2 baseline).
  Box-shadow blur not drawn; dotted/dashed borders drawn solid.

## 10. New dependencies

- `boa_engine` 0.22.0 + `boa_gc` 0.22.0 (optional, behind
  feature `js`). No other new dependency in M7. Both are
  pure-Rust crates; Boa is not a browser engine (it is a JS
  engine only — no DOM, no rendering), so it does not violate
  the project's forbidden-engine list.
