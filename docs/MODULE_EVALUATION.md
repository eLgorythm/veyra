# Module Evaluation — Veyra Milestone 10 (ES Modules)

Date: 2026-11-07. Status: **DONE**. Spike first, then implementation
against `docs/M10_PLAN.md`. No new dependencies. No engine switch.
No hand-written module system.

## 1. Spike results (verbatim, 2026-11-07)

Spike binary at `~/module-spike/` (moved from `/tmp/module-spike/`
after the /tmp disk-full failure; `Cargo.toml`: `boa_engine =
"0.22"`, edition 2021). Two compile fixes needed during the spike:
`use std::future::Future;` (edition 2021 does not prelude
`Future`), and `Context::builder()...build()` returns
`JsResult<Context>` (needs `.expect()`/unwrap) plus
`Module::get_value` takes a `JsString`, not `&str`.

- `ModuleLoader` trait (`module/loader/mod.rs:148`,
  `#[dynify]`): **one required method** —
  `async fn load_imported_module(self: Rc<Self>, referrer: Referrer, request: ModuleRequest, context: &RefCell<&mut Context>) -> JsResult<Module>` —
  plus optional `init_import_meta(self: Rc<Self>, import_meta: &JsObject, module: &Module, context: &mut Context)` (default empty).
  `Referrer` enum: `Module(Module)`, `Realm(Realm)`,
  `Script(Script)`; `Referrer::path()` returns the module/script
  path if any. `resolve_module_specifier` is path-based (not
  URL-based — Veyra does its own URL resolution).
- `Module` API (`module/mod.rs`): `Module::parse(src: Source,
  realm: Option<Realm>, context) -> JsResult<Self>` (path comes
  from `Source::with_path`); `Module::synthetic`,
  `Module::parse_json`, `Module::from_value_as_default`,
  `load() -> JsPromise`, `link() -> JsResult<()>`,
  `evaluate() -> JsResult<JsPromise>`, `load_link_evaluate() ->
  JsPromise` (load → then link → then evaluate),
  `namespace() -> JsObject`, `get_value(name) ->
  JsResult<JsValue>`, `path() -> Option<&Path>`. `Module` is
  `PartialEq`/`Eq`/`Hash` by `Gc::ptr_eq` (identity).
- Loader is installed via
  `Context::builder().module_loader(Rc<M>).build()`
  (`context/mod.rs:1158`); `Context::default()` uses
  `SimpleModuleLoader` rooted at `"."` (or `IdleModuleLoader`
  if that fails) — so `BoaRuntime::new` must switch from
  `Context::default()` to the builder.
  `Context::downcast_module_loader` exists (line 575).
- Dynamic `import()` goes through the loader:
  `vm/opcode/call/mod.rs:352` calls
  `loader.load_imported_module(...)` (and line 603 for the host
  hook). `import.meta` goes through the loader's
  `init_import_meta`: `vm/opcode/meta/mod.rs:71–93` creates a
  null-proto object and calls `.init_import_meta(&import_meta,
  &module, context)`.
- **Parsing inside `load_imported_module` is the established
  pattern:** the embedded loader
  (`module/loader/embedded.rs:141`) resolves the specifier,
  looks the module up, and calls `embedded.cache(&mut
  context.borrow_mut())` (which parses) inside the loader
  method, returning `async { result}` (a ready future). The
  loader can therefore fetch synchronously (Veyra's sync fetch
  hook) and return a ready future.
- Spike run result: **14/14 PASS**, all in one binary run:
  1. graph-load-link-evaluate: `load_link_evaluate` +
     `run_jobs` → `__out = Integer32(42)`, promise
     `Fulfilled(Undefined)`; default import `__greet = "hi"`;
     dep namespace `get_value("x") = Ok(Integer32(41))`.
  2. `import.meta.url` = `"http://example.com/meta.js"`
     (set via loader's `init_import_meta`); `import.meta.resolve`
     is **`undefined`** — Boa 0.22 does NOT provide it.
  3. Dynamic `import()` from a module works (`__dyn = 7`);
     dynamic `import()` from a classic script with a URL path
     works (`__dyn2 = 7`, eval returns a Promise object).
  4. Top-level await settles after `run_jobs` (`__tla = 5`,
     promise `Fulfilled`).
  5. Error shapes: syntax error in a dep, missing specifier,
     missing export (link error), bare specifier — ALL produce a
     `Rejected` promise; the importing entry does not evaluate
     (`__bad` stays `Undefined`).
  6. Cycle a↔b with live bindings works: `__cyc = "AB/BAB"` —
     **but ONLY with a deduped loader cache.** Without the
     cache, the same URL re-parsed into fresh `Module`
     identities on every load made Boa's graph DFS never
     terminate (binary stuck at 96.9% CPU, killed by 25 s
     timeout; output stopped after `error-bare-specifier`).
     With a `parsed: HashMap<String, Module>` cache in the
     loader, the cycle terminates. (The first cycle failure was
     a spike-test bug: the entry imported `getB` from
     `cycle-a.js`, which does not export it — link error,
     `__cyc` stayed `Undefined`; fixed by importing `getB` from
     `./cycle-b.js`.)
  7. Re-exports work: `export * from` + `export { x as ex}
     from` → `__re = 82`.
- Boa source facts verified while implementing:
  `JsPromise::state()` is public
  (`object/builtins/jspromise.rs:484`) returning
  `PromiseState::{Pending, Fulfilled(JsValue),
  Rejected(JsValue)}` (`builtins/promise/mod.rs:42`);
  `JsObject::own_property_keys(&self, context) ->
  JsResult<Vec<PropertyKey>>` (`object/operations.rs:413`);
  `Module::namespace(&self, context: &mut Context) ->
  JsObject` (`module/mod.rs:687`); `PropertyKey` implements
  `Display` (`property/mod.rs:709`); `Module::evaluate` on an
  already-Evaluated module returns the cycle root's existing
  promise (does not re-run — `module/source.rs:1033`).
- Test262 feasibility (2026-11-07): `git ls-remote
  https://github.com/tc39/test262.git HEAD` succeeded in ~2 s,
  HEAD `e4fbf57745c6aae3d1f12f181ecef78b1665d812`. Sparse
  checkout (`git clone --filter=blob:none --sparse --depth 1`,
  then `git sparse-checkout set test/language/module-code/`)
  took **~15 s, 14M, 755 `.js` files** — practical. Probe
  clone left at `~/test262-probe/` (not yet vendored into the
  repo).

## 2. Design (as implemented)

- `crates/veyra-js/src/loader.rs` — `VeyraModuleLoader` (Boa
  0.22 `ModuleLoader`, URL-based, never path-based),
  `ModuleFetchHook = Rc<dyn Fn(&str) -> Result<String,
  String>>`, `same_origin()` (scheme+host+effective port,
  duplicated from veyra-resource because veyra-js must not
  depend on veyra-resource), `resolve_specifier()` (relative
  `./`/`../`/`/` via `VeyraUrl::resolve`, absolute `http(s)://`
  as-is, bare specifiers → "bare specifier not supported (no
  import maps)", non-http(s) schemes → "unsupported module
  scheme"). Loader rules: same-origin check vs the *importing
  module's* URL (not the document URL) before calling the hook;
  per-URL parsed-module cache (load-bearing for cycles);
  `init_import_meta` sets `import.meta.url` to the absolute URL
  (`import.meta.resolve` stays absent). Referrer URL helper:
  accepts the referrer path only if it parses as a URL, else
  falls back to the document URL (inline scripts carry
  `script:<order>`, CLI evals carry `test`/`js-eval` — not
  URLs).
- `crates/veyra-js/src/runtime.rs` — `HostState` gains
  `module_fetch_hook: Option<ModuleFetchHook>`; `BoaRuntime`
  gains `module_loader: Rc<VeyraModuleLoader>` (js build);
  `BoaRuntime::new` now uses
  `Context::builder().module_loader(loader).build()`; new
  `set_module_fetch_hook()`, `module_count()`,
  `document_url()`; new `eval_module(source, url) ->
  Result<usize, JsError>` (always parses fresh — for inline
  entries and `js-eval --module`; returns distinct modules
  newly loaded, entry + deps), `eval_module_cached(source,
  url) -> Result<usize, JsError>` (reuses the loader cache for
  external entries; duplicate external entry re-runs nothing,
  returns 0 newly loaded), `eval_module_exports(source, url)
  -> Result<Vec<(String, JsValue)>, JsError>` (namespace
  exports, filtering out the namespace exotic object's
  `Symbol.toStringTag` key — it is not an export), and
  `parse_link_module(source, url) -> Result<(), JsError>`
  (parse + load + link, WITHOUT evaluating — for Test262
  `$DONOTEVALUATE` tests and negative tests whose expected
  failure phase is `parse` or `resolution`). Stub (no-`js`)
  versions of all four return the "JavaScript is disabled"
  error. Shared `run_module()` tail (load_link_evaluate +
  drain_jobs + read `PromiseState`; Pending after drain =
  error).
- **Entry-identity rule (found by Test262, §6):** `eval_module`
  and `eval_module_exports` register the freshly parsed entry
  in the loader cache under its URL BEFORE loading — unless
  the entry is inline (`url == document_url`), where two
  inline modules share the document URL but are distinct
  modules and must never be cache-deduped. Without this, a
  self-import resolved to a second parse of the same URL: the
  module evaluated twice and TDZ checks on its own bindings
  saw already-initialized values.
- `crates/veyra-js/src/executor.rs` — `ScriptKind { Classic,
  Module}`; `ScriptEntry` gains `kind`; `ScriptRunOutcome`
  gains `modules_loaded`, `modules_failed`; queue order is now
  **classic non-defer → modules (document order) → classic
  defer → classic async** (4 groups; module `async`/`defer`
  attributes collapse to document order among modules,
  documented honestly like M7's classic-async collapse);
  `collect_scripts`/`collect_scripts_with_sources` include
  module entries (inline module `url` = document URL; external
  module `url` = resolved absolute URL);
  `count_skipped_scripts` returns `modules: 0` (modules are
  entries now); `run_scripts` early-returns with
  `skipped_modules` = number of module entries when JS is
  disabled; module branch picks `eval_module_cached` when
  `entry.url != document_url`, else `eval_module` (two inline
  modules share the document URL but are different modules —
  must never be cache-deduped); size-cap skip on a module also
  increments `modules_failed`; a failed module never stops
  later scripts.
- `crates/veyra-resource/src/loader.rs` —
  `collect_resources` now collects `type="module"` `<script
  src>` as `ResourceKind::Script` requests (same MIME
  gate/caps as classic). No second fetcher anywhere.
- `crates/veyra-engine-api/src/lib.rs` — re-exports
  `ModuleFetchHook`, `ScriptKind`; new fields
  `module_resources: Rc<RefCell<Vec<LoadedResource>>>` (sink
  the module hook pushes into) and `resource_errors_synced:
  usize` (watermark); `setup_js` installs the module fetch
  hook (cfg `resources`) backed by `ResourceLoader::fetch`
  with `ResourceKind::Script` (MIME gate + caps; loaded
  sources pushed into the sink, failures return
  `err.reason`); `run_scripts` no longer overwrites
  `outcome.skipped_modules` (executor owns it), and after the
  run drains the sink into `loaded_resources()` and syncs
  loader errors added during the run into
  `resource_errors()` via the watermark; `load_subresources`
  clears the sink and sets the watermark after copying
  load-phase loader errors.
- CLI `crates/veyra-cli/src/main.rs` — help text updated
  (`veyra js` runs inline + module scripts; external module
  entries are fetched by absolute http(s) URL; same-origin
  rule: a file:// page cannot import http(s) modules);
  `veyra js-eval` now accepts `--module` (evaluates as a
  module via `eval_module_exports`, prints `name = {value:?}`
  per export or `(no exports)`; without it `import` stays a
  syntax error; no fetch hook in js-eval, so imports fail
  with a recorded error).
- CLI `crates/veyra-cli/src/js_fuzz.rs` — added
  `MODULE_FRAGMENTS` (34 bounded fragments: exports, imports,
  dynamic import, `import.meta`, TLA, bare/cross-origin/
  bad-scheme, syntax error, bounded `for` loop),
  `random_module()`, and `canned_module_hook()` serving
  `./m.js` (`export const x = 1; export default 42;`) and the
  `./cycle-a.js` ↔ `./cycle-b.js` cycle; `run_js_fuzz` part
  (c) runs one `eval_module` per iteration on a fresh runtime
  with the canned hook, under `catch_unwind`, with the same
  slowest/panic reporting as parts (a)/(b); the summary now
  counts `iterations * 3`.
- Bench `crates/veyra-cli/src/bench.rs` — new
  `run_module_bench()` (cfg `all(js, network, resources)`,
  same local-server pattern as `run_resource_bench()`):
  10-module import chain via `Engine::navigate`, module with
  top-level await, module page vs classic-script page (10
  inline modules vs 10 inline classic scripts, same DOM work).
  Numbers in §5.

## 3. Deviations from M10_PLAN.md

1. **`modules_loaded` counts only modules loaded by successful
   entries.** On a failed entry, the count of dependencies that
   did load is dropped (they stay cached but are not counted
   until an entry using them succeeds). Rationale: the count is
   returned by `eval_module`/`eval_module_cached`, which return
   `Err` on failure — there is no channel for a partial count.
   The executor records the failure in `modules_failed`
   instead. No plan API changed; the counting semantics are
   documented here and in the `eval_module` doc comment.
2. **`eval_module_exports` filters `Symbol.toStringTag`.**
   The namespace exotic object carries it (`"Module"`); it is
   not an export. The plan did not mention it; filtering is the
   only honest listing.
3. **Entry registration in the loader cache (§2).** The plan
   said the loader dedupes by URL; it did not say the *entry*
   itself must be registered before loading. Test262 proved it
   is required for self-imports (see §6). The inline-entry
   exemption (`url == document_url`) is new logic, pinned by
   the executor tests (two inline modules are different
   modules) and by `module_two_module_graph_named_default_and_dedupe`
   (entry URL == document URL → no insert → `module_count()
   == 1` still holds).
4. **Test262 negative-phase check is lenient.** A negative
   test passes if it fails at the expected stage (parse/link
   via `parse_link_module`, runtime via `eval_module`); the
   harness does NOT distinguish the error kind by message
   (Boa's parse/link errors are both usually `SyntaxError`
   with a position string, and message-sniffing would be
   fragile). Documented in the harness header and in §6.
5. **`veyra js` smoke page (file://) cannot import http(s)
   modules from an inline module.** The inline module's
   referrer is the file:// document URL, so an absolute
   http(s) import is cross-origin and fails closed — correct
   per the same-origin rule, not a bug. The engine integration
   tests (`tests/modules.rs`, http document URL) cover inline
   relative imports. The CLI help text states the rule.

## 4. Test results

`cargo build` zero warnings (default and release). `cargo test`
(all green — final totals in the verification section of the
M10 report; baseline 376 + new).

| Suite | Result |
| --- | --- |
| `veyra-js` unit (default) | 56/56 (was 38 pre-M10; +18: 2-module graph + dedupe, cycle live bindings, re-exports + side-effect, TLA, dynamic import from module and classic, `import.meta.url` + no `resolve`, bare specifier fails, cross-origin + bad scheme fail (hook never called), missing export + syntax-error-in-dep fail, missing specifier fails, no-hook entry parses but import fails, classic global readable from module / module `let` invisible to classic, `eval_module_exports` listing, `eval_module_cached` reuse, self-import evaluates once + TDZ throws) |
| `veyra-js` stub (no-default-features) | 7/7 |
| `veyra-engine-api/tests/modules.rs` (new) | 11/11 (inline module mutates DOM; external module + relative import chain, dep fetched once, both URLs in `loaded_resources()`; ordering pinned `"c1,c2,m1,m2,d,"`; module reads classic globals (`30:99`) but classic sees `typeof modLet == 'undefined'` and direct read throws `ReferenceError`; TLA runs before later defer script; module 404 → page renders + later classic runs + error in `resource_errors()` only; wrong MIME → `BadContentType`; cross-origin import fails closed; bare specifier fails; importing a 404 module fails link; `set_scripts_enabled(false)` disables modules too) |
| `veyra-engine-api/tests/resources_no_network.rs` (new test) | external module skipped + recorded without network |
| `veyra-engine-api/tests/js.rs` (updated) | module scripts run, non-classic types still skipped |
| `veyra-js` Test262 subset | 581/582 = 99.8% (see §6) |
| `veyra-paint` `--features real-text` | 40/40 (unchanged) |
| Full workspace | **410/410** (baseline 376 + 34 new; final verification after the timer-test fix and the js.rs test split) |

Executor tests updated to the new behavior (not weakened —
behavior change mandated by M10): `collect_scripts_classifies_and_orders`
(5 entries, module at index 2, `skipped.modules == 0`);
`run_scripts_order_and_throwing_script_does_not_stop` (marks
now `"a,b,mod,d,s"`, ran 4);
`collect_scripts_with_sources_joins_external_in_order` (module
`/mod.js` now joined, 6 entries); `run_scripts_inert_without_js`
(module entry counted as skipped, 1). New executor tests:
`run_scripts_module_failure_does_not_stop_later_classic`,
`run_scripts_module_counts_and_imports`,
`run_scripts_duplicate_external_module_runs_once` (side effect
runs once, `modules_loaded == 1`).

Drive-by fix (pre-existing M7 test, not an M10 behavior
change): `runtime::tests::timers_timeout_fires_once` was
flaky — it failed ~20% of runs (2/10 in a loop, 1/3 full
workspace runs). Root cause: `setTimeout` schedules against
`HostState.now`, which is set when the runtime is created,
but the test took `t0` after `BoaRuntime::new_empty()` —
and runtime creation can exceed 50 ms under parallel load
(a full `boa_gc` sweep), so the first `tick(t0 + 50ms)`
already fired the 100 ms timer. Fix (test-only, intent
unchanged): anchor the runtime clock with `tick(t0)` before
the `eval`, making `due == t0 + 100ms` exact. Verified
20/20 green after the fix. The test's assertions are
unchanged; nothing was weakened.

## 5. Fuzz + bench results

`veyra js-fuzz --iterations 2000` (release binary, module
part (c) included): **0 panics / 6000 iterations** (slowest
iteration 1128: 1,317,634 µs — the known Boa GC sweep, same
phenomenon as M7; the SLOW lines in parts (a)/(b) are the same
GC sweep, not the script). Regression fuzzers (release, 100
each): resource-fuzz 0 panics / 200, image-fuzz 0 panics /
200, net-fuzz 0 panics / 100, composite-fuzz 0 panics / 100.

Module benches (release, median of 7, local server — a floor,
not internet performance):

| Bench | Median |
| --- | --- |
| graph-10 (10-module import chain, navigate) | 4.14 ms |
| module-tla (module with top-level await) | 1.54 ms |
| page-module (10 inline modules, same DOM work) | 2.89 ms |
| page-classic (10 inline classic scripts, same DOM work) | 2.65 ms |

The module page is ~9% slower than the equivalent classic
page (2.89 vs 2.65 ms) — the parse+link cost of 10 module
records vs 10 scripts. For comparison, the M8 resource
benches on the same run: page-cold 4.57 ms, page-warm 2.82 ms,
page-external-js 4.41 ms, page-inline-js 1.54 ms.

`veyra js` smoke (hand-written page, local server
127.0.0.1:8911, release binary): external entry module
`entry.js` importing `./dep.js` mutated the DOM
(`entry41`); the inline module's absolute http(s) import
failed closed with `cross-origin module import not
supported` (file:// document origin — correct, see §3.5);
the deferred classic script confirmed `typeof modLet ===
'undefined'` and a direct read throws `ReferenceError`
(final DOM: `entry41|typeof=undefined:ReferenceError`);
`resources: loaded=2 failed=0 bytes=107`. `veyra js-eval
--module "export const a = 1; export default function f() {
return 2; } export const b = 'x';"` prints `a = Number(1.0)`,
`b = String("x")`, `default = Object(2)`; classic `js-eval`
with an `import` statement is a syntax error (exit 1).

## 6. Test262 subset — `test/language/module-code/`

Vendored: `tests/test262/module-code/` (755 files) +
`tests/test262/harness/` (34 files) + `tests/test262/LICENSE`
(BSD), from tc39/test262 HEAD
`e4fbf57745c6aae3d1f12f181ecef78b1665d812` (sparse checkout,
2026-11-07). Harness: `crates/veyra-js/tests/test262_modules.rs`
(1 test, runs all files, prints a failure list + summary, and
asserts the pass rate stays ≥ the floor).

**Result: 581/582 = 99.8% passed** (ran 582, skipped 173).
Floor `MIN_PASS_RATE = 0.99`, set just below the measured rate
(WPT-style gate; do not lower it to hide a regression).

Skipped (173): 156 `_FIXTURE.js` files (imported by other
tests, never run standalone); 16 in `import-attributes/` /
`source-phase-import/` (out of M10 scope); 1 by feature
(`source-phase-imports*` in `ambiguous-export-bindings/`).

Failure history (honest): the first run was **554/583 =
95.0%** (29 failures). 27 of them were one Veyra bug — the
entry module was not registered in the loader cache, so a
self-import became a second module identity that evaluated
first (see §2 entry-identity rule and §3.3). Fixing that one
rule moved the suite to 580/582. One more failure was a
harness bug: script-mode tests were evaluated with the dummy
filename `test262-script`, so dynamic `import()` from a
classic script had no URL referrer and the async test hung
at `await executionStartPromise` (`$DONE` never called);
passing the entry URL as the script path fixed it (581/582).

The single remaining failure is a **Boa 0.22 bug, not a
Veyra bug**:

- `eval-export-dflt-expr-cls-name-meth.js` — `export default
  (class { static name() { return 'name method'; } })`, then
  `import C from ...; C.name()` → `TypeError: not a callable
  function`. Probe (temporary test, deleted after):
  `typeof C.name` is `"string"` for the default export — Boa
  sets the class's `name` property to `"default"`
  unconditionally — while the identical class as a *named*
  export keeps `typeof K.name == "function"` and `K.name()`
  returns `'m'`. Per spec (ExportDeclaration `export default
  ClassDeclaration`, step 4), the name is set only if the
  value has no own `name` property; the static `name` method
  IS an own property, so it must be preserved. The same
  failure would occur in any Boa 0.22 host. Fixing Boa's
  class-naming is out of M10 scope (not the module system);
  recorded here, not hidden.

Harness limitations (documented, not hidden):

- Negative-phase check is lenient (§3.4): any error at the
  expected stage passes; error kinds are not distinguished by
  message.
- No `$262` host object is provided. Only 3 files in this
  directory use `$262`, all source-phase tests (already
  skipped).
- Script-mode `$DONOTEVALUATE` has no parse-only API in the
  runtime, so such a file would be skipped; none exists in
  this directory (the one script-mode file,
  `top-level-await/new-await-script-code.js`, tests that
  `await` is not a keyword in scripts — it passes as a
  script).
- The harness runs in debug `cargo test` in ~22 s (755
  files, one fresh runtime each). No infinite loops exist in
  the corpus (grep for `while (true` / `for (;;` = 0 hits),
  so a hanging file cannot stall the suite on this corpus.

## 7. Known gaps (not in M10, unchanged from the plan)

- No import maps; bare specifiers fail (recorded error).
- No JSON/CSS modules (`Module::parse_json` exists in Boa
  but is unwired).
- Cross-origin modules fail closed (no CORS).
- No `import.meta.resolve` (Boa 0.22 does not provide it).
- No `load`/`DOMContentLoaded` events; no `style` object;
  no `document.write`/`remove()`; no `XMLHttpRequest`/
  `WebSocket`/storage; no DevTools; no shells.
- Module loading is synchronous/blocking (same as M8
  classic scripts); no `<base>`; `srcset` not collected; GIF
  first frame only; no SVG decode.
- A decode-failed resource still counts as BOTH `loaded` AND
  `failed` (M8 wart, unchanged).
- `__veyra_refs` is visible to page code; `JsError.line`
  is always `None`; no preemption (a looping module blocks
  the engine — same as M7 classic scripts).
- The one Boa bug in §6 (`export default` anonymous-class
  `name` overwrite) is the only known Test262 failure in this
  subset.
