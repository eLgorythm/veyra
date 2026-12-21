# Veyra Milestone 10 — Implementation Plan (ES Modules)

Status: **DONE (2026-11-07).** Verified baseline before M10:
`cargo test` **376/376 green** (M1–M9), `cargo build` zero warnings.
Final: `cargo test` **410/410 green** (376 + 34 new), `cargo build`
zero warnings; js-fuzz 2,000 iterations, 0 panics (release,
6,000 checks incl. module part); Test262 module-code subset
581/582 = 99.8%. Evidence: `docs/MODULE_EVALUATION.md`.
**Do not rewrite M1–M9. Do not start shells. Do not implement
import maps, `XMLHttpRequest`, `WebSocket`, storage, or DevTools.**
M10 is what El ordered (2026-11-07, "Gas, lanjut ES modules") and
what `docs/ROADMAP.md` + `docs/ENGINE_DECISIONS.md` §18 name as
the next step: modules are the biggest remaining JS gap from
M7/M8, and the Phase 4 exit (Test262 subset) is still open.

Read first: `crates/veyra-js/src/executor.rs` (the whole file —
`collect_scripts`, `ScriptEntry`, `skipped_modules`,
`count_skipped_scripts`, the M7/M8 queue),
`crates/veyra-js/src/runtime.rs` (BoaRuntime, `eval`, `drain_jobs`,
`tick`, the fetch hook, `HostState`),
`docs/JS_EVALUATION.md` §spike (line 69: "`Module::parse` works;
module *loading* needs a `ModuleLoader` (M7 skips modules)") and
§8 (the engine-seam honesty note),
`crates/veyra-resource/src/loader.rs` (fetch path, caps, MIME
rules — modules reuse it, they do not build a second fetcher),
`docs/RESOURCE_EVALUATION.md` §8 (fetch jobs drain during
`run_scripts` — modules must fit the same job-draining model),
`docs/ROADMAP.md` Phase 4 (exit test + Test262 subset).

## Audit findings (verified 2026-11-07, do not re-assume)

- **Modules are skipped + counted everywhere:** `type=module`
  scripts (inline and external) are counted in
  `skipped_modules` / `counts.modules` and never executed
  (executor.rs:108, 164, 232; engine-api lib.rs:355). The M7
  test `external_script_src_is_skipped_and_never_fetched` was
  replaced in M8 by a failure-tolerance test — module scripts
  still have the skip behavior; M10 removes it for `type=module`
  only. Other non-classic types (e.g. `type="text/plain"`,
  `type="application/json"`) stay skipped + counted.
- **Boa 0.22 HAS a module system** (read from the registry
  source, `boa_engine-0.22.0/src/module/` — not assumed):
  `Module::parse`, `Module::synthetic`, `Module::parse_json`,
  `Module::load()` → `JsPromise`, `Module::link()` →
  `JsResult<()>`, `Module::evaluate()` → `JsResult<JsPromise>`,
  `Module::load_link_evaluate()` → `JsPromise`,
  `Module::namespace()`, `Module::get_value()`,
  `ModuleRequest` (specifier + attributes),
  `resolve_module_specifier`, and a `ModuleLoader` trait
  (`module/loader/mod.rs:148`) with an embedded loader and a
  filesystem loader (`new(root: Path)`). The filesystem loader
  is path-based and is NOT what Veyra wants — M10 implements a
  URL-based loader backed by veyra-resource.
- **Dynamic `import()` and `import.meta`:** references exist in
  Boa's bytecompiler/VM, but whether they work end-to-end with a
  custom loader is NOT established — the spike decides (below).
  Do not promise them until the spike proves them.
- **The engine is synchronous; module evaluation is promise-
  based.** `Module::evaluate()` returns a promise; jobs drain
  through the existing `drain_jobs`/`tick_js` model (M8
  established that fetch jobs drain during `run_scripts`).
  Module evaluation must fit that model — no new threading, no
  async leaking into `Engine`.
- **Module scripts are deferred by nature** (HTML spec: module
  scripts execute after parsing, in document order for the
  entry points). The M7 queue already orders plain → defer →
  async; module entries join the queue as deferred entries
  (after classic non-defer scripts, in document order among
  themselves) — the executor owns this ordering, and the plan
  below pins it.

## Spike (do this FIRST, record verbatim in `MODULE_EVALUATION.md`)

1. **Read the `ModuleLoader` trait** (`module/loader/mod.rs:148`
   onward): list its exact required methods (names, signatures)
   and what the loader must return for a specifier (a `Module`,
   an error, or a promise?). Record them verbatim.
2. **Minimal module graph in a scratch binary:** register a
   custom in-memory loader (two modules, one importing the
   other), `Module::parse` the entry, `load_link_evaluate`, drain
   jobs, and read an exported binding via `namespace()` /
   `get_value()`. Record what works and the exact call sequence.
3. **Dynamic `import()`:** from inside an evaluated module (and
   from a classic script), call `import('./b.js')` and record
   whether it resolves through the custom loader, rejects, or
   throws synchronously. Record the outcome honestly.
4. **`import.meta`:** evaluate a module that reads
   `import.meta.url` and record the value (or the error if it is
   absent). `import.meta.resolve` — record present/absent.
5. **Error shapes:** a module with a syntax error, an import of
   a missing specifier, and a link error (missing export) — record
   the exact error kind/message Boa produces for each, so the
   implementation maps them to `JsError`/`ResourceError` without
   inventing messages.
6. **Top-level await:** a module with top-level `await` —
   record whether `evaluate()`'s promise settles after draining
   jobs, and whether the entry script's later statements wait.
7. **Test262 feasibility:** evaluate fetching the Test262
   `test/language/module-code/` subset (sparse checkout of
   tc39/test262). Record size/time; if it is impractical in this
   sandbox, the M10 corpus is hand-written (see Tests) and the
   Test262 subset run is recorded as an open item, not faked.

If `Module::parse` + a custom loader cannot build a working
graph on Boa 0.22, STOP and report — do not hand-roll a module
system, do not switch JS engines unilaterally.

## Architecture (no new crate — modules live in veyra-js + veyra-resource wiring)

```
veyra-js (executor.rs: module entries + module graph runner; runtime.rs:
          ModuleLoader implementation "VeyraModuleLoader" backed by the
          Engine-provided fetch hook — same hook fetch() uses, same client)
veyra-resource (no changes expected except: expose a fetch-by-URL helper
          the loader can call for module sources, if one does not already
          exist — reuse, do not duplicate the fetcher)
veyra-engine-api (Engine: module scripts now execute; ScriptRunOutcome
          gains module counts; no new Engine API unless the implementer
          proves one is needed — record it if so)
veyra-cli (veyra js runs modules; js-fuzz gains module-shaped inputs;
          bench section for modules)
```

## veyra-js — module contract (exact behavior; note deviations in docs)

```rust
// executor.rs additions
pub enum ScriptKind { Classic, Module }
pub struct ScriptEntry {
    pub source: String,            // inline source OR fetched source (external)
    pub kind: ScriptKind,          // NEW: replaces the module-skip branch
    pub defer: bool, pub async_: bool, pub order: usize,
    pub url: Option<String>,       // NEW: absolute URL of an external script, or the document URL for inline
}
pub struct ScriptRunOutcome {
    pub ran: usize,
    pub errors: Vec<JsError>,
    pub skipped_modules: usize,    // now 0 in practice — KEPT for API stability, always 0 unless a module is skipped for a recorded reason
    pub skipped_types: usize,
    pub skipped_external: usize,
    pub modules_loaded: usize,     // NEW: distinct modules loaded (entry + deps, deduped)
    pub modules_failed: usize,     // NEW
}
```

**Module loading rules (the core of M10):**
- Entry points: `<script type="module">` inline (base URL =
  document URL) and `<script type="module" src="...">` (fetched
  through veyra-resource, same caps/MIME/redirect/TLS rules as
  M8 classic scripts). `async`/`defer` attributes on module
  scripts: module scripts are deferred by default; `async`
  makes them execute as soon as loaded (in practice, with
  synchronous loading, document order — document the collapse
  honestly, as M7 did for classic async).
- **Specifier resolution:** relative (`./x.js`, `../x.js`) and
  absolute (`/x.js`, `https://…`) specifiers resolved against
  the importing module's URL (entry: document URL) via
  `VeyraUrl::resolve`. **Bare specifiers** (`import 'lodash'`,
  `import 'react'`) are NOT resolved — no import maps in M10;
  they fail the link phase with a recorded error (the exact
  error is whatever the loader returns — spike §5 pins it).
- **Same-origin only in M10.** A module import from another
  origin fails with a recorded error (fail closed, consistent
  with `fetch()` in M8). The HTML `crossorigin` attribute is
  NOT implemented in M10 — a cross-origin module fails even with
  it (documented). CORS for modules is a later milestone, not a
  silent bypass.
- **Dedupe + cycles:** each absolute URL loads and instantiates
  ONCE per document (the loader caches by URL). Cyclic imports
  work through Boa's link phase (live bindings) — test a 2-module
  cycle explicitly.
- **Strict MIME:** module sources must pass the same JS MIME
  check as M8 classic scripts; anything else → `ResourceError`
  (`BadContentType`) and the entry is recorded failed.
- **Errors never stop the page:** a failed module (fetch/parse/
  link/eval error) is recorded in `ScriptRunOutcome.errors` and
  in `Engine::script_errors()`; later scripts (classic and
  module) still run. The failing module's namespace is not
  usable — an import of it fails the importing module's link
  phase (spec behavior; test it).
- **Top-level await:** supported through the promise + job-drain
  model — the entry module's evaluation promise is drained by
  `run_scripts` (same as M8 fetch jobs), so a page's later
  classic scripts run after the module's top-level await settles
  only if the queue order says so (module entries are deferred —
  they run after classic non-defer scripts; document the exact
  interleaving the implementation produces, with a test pinning
  it).
- **Dynamic `import()`:** IF the spike proves it works with the
  custom loader, wire it (same resolution + same-origin + MIME
  rules; returns `Promise<namespace>`). If the spike shows it
  does not work, it stays a `ReferenceError`-free gap: `import()`
  in that case throws/rejects per Boa's behavior — record
  exactly what happens, do not fake it.
- **`import.meta.url`:** expose the module's absolute URL (per
  spike §4). `import.meta.resolve` — only if Boa provides it;
  otherwise absent (documented).
- **What modules CANNOT do in M10:** no import maps, no JSON
  modules (`import data from './x.json' with { type: 'json' }`
  — `Module::parse_json` exists in Boa, but wiring JSON modules
  is NOT in scope; record as a gap), no CSS modules, no
  `import.meta.resolve` unless Boa provides it, no cross-origin
  modules, no bare specifiers.

## `Engine` integration

- `load_html` / `navigate` run module entries through the same
  `run_scripts` path (module entries are part of the queue, not
  a second pass). `Engine::script_errors()` includes module
  errors; `Engine::loaded_resources()` includes fetched module
  sources (they are resources — reuse the M8 accounting, do not
  build a second list).
- `Engine::set_scripts_enabled(false)` disables classic AND
  module scripts. The `js` feature off → modules inert like
  everything else.
- Module evaluation promises are drained inside `run_scripts`
  (M8 precedent: fetch jobs drain there); `tick_js` drains any
  stragglers (e.g. dynamic-import promises settling later).

## Security (non-negotiable, test the negative cases)

- Same-origin only for module imports (above); no CORS bypass.
- Strict MIME for module sources; no `javascript:` URLs.
- Caps from M8 apply to module fetches (count/bytes/total —
  module sources count toward the document's resource caps).
- A module cannot import the Engine's internals: the loader
  only serves URLs fetched through the resource loader; there
  is no `veyra:` or internal scheme (test that
  `import 'veyra:internal'` fails).
- Errors never leak Rust internals (JS-level strings only).

## Tests (all must pass; do not weaken M1–M9 tests)

- `veyra-js` unit tests (module graph runner, loader unit):
  parse + link + evaluate a 2-module graph from in-memory
  sources; dedupe (same URL imported twice = one fetch, proven
  with the counting client); cycle (a↔b, live bindings);
  re-exports (`export * from`, `export { x } from`); default +
  named + namespace imports; side-effect-only import;
  top-level await (module awaits a resolved promise, then sets
  a global the test reads); dynamic `import()` (only if the
  spike proves it — else a test pinning its exact failure);
  `import.meta.url`; bare specifier fails; cross-origin import
  fails; missing export fails link; syntax error in a dep fails
  the entry with a recorded error; a failed module does not stop
  a later classic script.
- `veyra-engine-api` tests (`tests/modules.rs`, local test
  server — reuse the M6/M8 harness): inline `<script
  type="module">` mutates the DOM; external module script
  mutates the DOM; module importing a relative module (both
  fetched, DOM mutated by the dep); module importing a classic
  classic script's global is shared, but module top-level
  bindings are module-scoped: a module CAN read a classic
  script's global `var` / `window.x` (same global scope — assert
  it), while a classic script CANNOT read a module's top-level
  `let` (assert `typeof` from classic is `'undefined'` and a
  direct read throws `ReferenceError`); ordering (classic
  non-defer → module entries in document order → classic defer,
  pinned by markers); module 404 → page renders, error recorded,
  later scripts run; no-network build → modules skipped +
  recorded, inline classic still runs.
- **Test262 subset (ROADMAP Phase 4 exit, first step):** IF the
  spike §7 shows the fetch is practical, vendor ONLY
  `test/language/module-code/` (sparse checkout) and run it
  through a small harness that reports pass/fail per file with
  the Test262 `$DONOTEVALUATE` / `negative` handling for the
  cases in scope; report the pass rate honestly (do NOT claim a
  Test262 pass rate from the hand corpus). If the fetch is
  impractical, the hand corpus stands and the evaluation doc
  records the Test262 subset run as an open item with the exact
  reason.
- Fuzz (all **release**): `js-fuzz` extended with module-shaped
  inputs (random `import`/`export` strings into `eval` as
  modules — eval of a module source must never panic; 2,000
  iterations, 0 panics); re-run `resource-fuzz` 100,
  `image-fuzz` 100, `net-fuzz` 100, `composite-fuzz` 100 as
  regression.
- Benchmarks: extend `veyra bench` with a module section
  (release, median of 7): parse+link+evaluate a 10-module graph
  (local server), a module with top-level await, module page vs
  classic-script page. Real numbers only.

## CLI

- `veyra js <file.html>` — unchanged behavior, plus module
  scripts now execute (inline modules; external modules via
  absolute http(s) URLs in the file, per the M8 file://
  limitation — document it in the CLI help text if the command
  prints a resource summary).
- `veyra js-eval` — add a `--module` flag: evaluates the
  expression as a module (top-level `import`/`export` allowed;
  prints the namespace's exported bindings). Without the flag,
  `import` stays a syntax error (classic goal).
- `veyra js-fuzz` — gains module-shaped inputs (see Tests).

## Docs to update (in the same work)

- New `docs/MODULE_EVALUATION.md`: spike outcomes (loader trait
  methods verbatim, dynamic import + import.meta findings, error
  shapes, TLA finding, Test262 feasibility), coverage table
  (import/export forms, cycles, TLA, dynamic import, import.meta),
  test/fuzz/bench numbers, known gaps (import maps, JSON/CSS
  modules, cross-origin, bare specifiers, `import.meta.resolve`
  if absent).
- `docs/JS_EVALUATION.md`: update the modules row (was: skipped).
- `docs/ARCHITECTURE.md`: module graph, loader, queue ordering
  with modules.
- `docs/ROADMAP.md`: Phase 4 M10 checked with date + numbers;
  Phase 4 exit status (Test262 subset: done with a number, or
  open with the reason). Name the next milestone (the
  implementer's recommendation — genuinely open: performance pass
  for the M9 slowdown, responsive layout, DevTools, or shells if
  the environment allows).
- `docs/COMPATIBILITY.md`: JavaScript → Partial, modules listed
  exactly (what works, what does not).
- `docs/ENGINE_DECISIONS.md`: append §19 (URL-based loader over
  Boa's filesystem loader, same-origin modules, deferred queue
  position, Test262 decision).
- `docs/BENCHMARKS.md`: module bench numbers (real only).
- `README.md`: M10 status line.

## Verification before reporting

`cargo build` (zero warnings), `cargo test` (all green, old 376 +
new), `cargo test --no-default-features -p veyra-engine-api
-p veyra-js` (modules inert, tests green),
`cargo test --features real-text -p veyra-paint` (still green),
`veyra js-fuzz --iterations 2000` (**release**, module-shaped
inputs included), `veyra bench` (release, module section),
`veyra js` smoke on a hand-written page (inline module + an
external module importing a relative module, both mutating the
DOM; verify console output, final DOM, and that a classic script
cannot read the module's top-level `let`). Report ONLY measured
numbers. If something is not implemented, say so in the docs and
the final message — never claim it.
