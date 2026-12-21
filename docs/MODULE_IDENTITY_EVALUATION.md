# M118 Evaluation — Module namespace identity across realms (probe-only)

## §0. Summary

**Verdict: DONE — probe-only, zero engine change.** The question
was whether the same ES module imported in two realms gives
distinct namespace objects, runs its body once per realm, and
keeps exported mutable state isolated per realm (one module map
per realm, per the spec). The structure already did that: each
runtime builds its own `VeyraModuleLoader` with its own `parsed`
cache. Both probes — two new engine tests and a new 5-assertion
BiDi gate — PASS on first run, with no engine change. The
probes are kept as permanent regressions (regressions 132 →
133); they are the tripwire against any future loader-sharing
regression.

What shipped: 2 engine tests
(`module_identity_distinct_across_realms`,
`module_identity_same_realm_reuses_namespace`,
`crates/veyra-js/src/runtime.rs`) + 1 BiDi gate
(`crates/veyra-bidi/tests/client/puppeteer-module-identity-bidi.mjs`,
5/5 exit 0). No `.rs` file outside the test module changed;
no production code changed at all.

## §1. What the plan asked for

Plan `docs/M118_PLAN.md` (§1 audit, parent-verified):

1. Probe first (§2): engine-level tests (§2.1) + a BiDi gate
   (§2.2) for module identity across realms. Fix the engine
   ONLY if a probe actually fails, with the spec rule cited.
2. If all probes pass, close as a probe-only verdict
   (M99/M116 shape) with zero engine change and the probes
   kept as permanent regressions.
3. Do NOT touch `run_scripts` order (M115), the owner-tag
   (M117), or the sandbox lifecycle (M111).

## §2. The probes

### §2.1 Engine-level probe (2 new tests, `runtime.rs`)

Both tests use the existing `module_runtime` helper (a main
runtime at `http://example.com/page.html` with a canned module
fetch hook) plus `BoaRuntime::new_sandbox(&main.shared_doc())`
for the second realm. The module under test:

```js
window.__runs = (window.__runs || 0) + 1;
export let x = 1;
export function setX(v) { x = v; }
export function getX() { return x; }
```

**`module_identity_distinct_across_realms`** — the same URL
evaluated via `eval_module_cached` in main and in the sandbox:

- Body runs once per realm: `window.__runs == 1` in main and
  `== 1` in the sandbox (not 0 = shared instance, not 2 =
  double evaluation).
- Distinct namespaces: `GetModuleNamespace` is cached per
  module instance (Boa 0.22 `Module::namespace`, `[[Namespace]]`
  slot), so two calls on the SAME module give the SAME object
  (asserted as a stability guard first) — and the two realms'
  namespace objects differ (`assert_ne!`). The objects are
  reached through the per-runtime loader cache
  (`rt.module_loader.cached(url)`), which the tests module can
  read because it lives in the same file.
- Mutable state is isolated: a dynamic `import()` in main
  calls `setX(42)` and reads back 42; a dynamic `import()` in
  the sandbox still reads `getX() == 1`.
- Neither the mutation nor the dynamic imports re-ran the
  body (`__runs` still 1 in both realms), and no fetch-hook
  call was needed (the entry was cached by the time
  `import()` ran — `seen` is empty).

**`module_identity_same_realm_reuses_namespace`** — the §2.1(4)
control: `eval_module_cached` twice in one runtime loads 1
then 0 new modules, the counter stays 1, the namespace object
is identical across two `namespace()` calls, and two dynamic
`import()`s return `===` identical namespaces.

Result: **2/2 pass** (first run, no engine change).
Log: `~/workspace/m118-logs/` (test run output; the two tests
were run as `cargo test -p veyra-js --lib module_identity`).

Note on the dynamic-import path: the engine tests use
`eval_awaited` (microtask drain, no timer) with an absolute-URL
import from an eval whose filename is `"test"` — the loader's
`referrer_url` falls back to the document URL. The BiDi gate
below additionally proves the RELATIVE-URL case from a real
evaluate, where the same fallback applies.

### §2.2 BiDi gate — `puppeteer-module-identity-bidi.mjs`, 5/5 exit 0

Log: `~/workspace/m118-logs/gate1-bidi.log`. A local HTTP
fixture serves `/page` (plain HTML, no module script) and
`/m.js` (the same module source as §2.1, `content-type:
text/javascript`). All imports are dynamic `import()`s issued
from evaluates — the main realm via Puppeteer `page.evaluate`,
the sandbox realm via a raw-WS `script.evaluate` with a
`sandbox: 'iso'` target (realm pre-registered with
`script.createRealm`, M107).

1. (main-import) Main `await import('/m.js')` → `x=1`,
   `runs=1`. PASS.
2. (sandbox-import) Sandbox `await import('/m.js')` →
   `x=1`. PASS — the dynamic import from a sandbox evaluate
   works on a same-origin relative URL (referrer falls back
   to the document URL; no cross-origin error).
3. (body-once-per-realm) Sandbox `window.__runs=1`, main
   `window.__runs=1`. PASS.
4. (mutation-isolated) Main `setX(42)` reads back 42 in
   main; sandbox `getX()=1`. PASS.
5. (same-realm-identity) Main `import()` twice → `a === b`
   is `true`; body still ran once (`runs=1`). PASS.

```
[puppeteer-module-identity-bidi] PASS (main-import) x=1 runs=1
[puppeteer-module-identity-bidi] PASS (sandbox-import) x=1
[puppeteer-module-identity-bidi] PASS (body-once-per-realm) sbx=1 main=1
[puppeteer-module-identity-bidi] PASS (mutation-isolated) main=42 sbx=1
[puppeteer-module-identity-bidi] PASS (same-realm-identity) same=true runs=1
{"ok":true,"failures":[],...}
```

The gate is kept as a permanent regression: it rides the
`puppeteer-*.mjs` glob in `run-regressions.sh` (regressions
132 → 133). No CDP-side gate: module identity is an engine
property, observable identically over CDP.

### §2.3 What the probes do NOT cover

- A direct cross-realm `===` on the two namespace objects:
  not observable — a namespace object from one realm cannot
  be passed into the other realm for comparison. The
  observable consequences (body-once-per-realm, mutation
  isolation) are the proof, plus the Rust-level
  `assert_ne!` on the namespace objects in §2.1.
- `<script type="module" src>` entry modules in a sandbox
  realm: page scripts run in the main realm; sandboxed init
  scripts are classic scripts. The dynamic-import path is
  the observable one for sandboxes.
- Worker realms, import maps, cross-origin modules: out of
  scope (see §6).

## §3. What was built

- 2 engine tests in `crates/veyra-js/src/runtime.rs` (test
  module only; no production code touched):
  `module_identity_distinct_across_realms` and
  `module_identity_same_realm_reuses_namespace`.
- 1 BiDi gate:
  `crates/veyra-bidi/tests/client/puppeteer-module-identity-bidi.mjs`
  (5 assertions, exit 0).
- **Zero engine change.** No production `.rs` file was
  modified. `git`-less repo: verified by inspection — the
  only modified files are the test module in `runtime.rs`
  and the new gate script (plus this eval doc and the plan).

## §4. Gates

- Gate 1 BiDi `puppeteer-module-identity-bidi.mjs`: **5/5
  exit 0** (first run).
- Engine tests: **2/2** (first run), full `veyra-js --lib`
  suite green (see §5).

## §5. Verification tallies (builder runs; parent verifies independently)

Builds debug + release: exit 0 (logs `build-debug.log`,
`build-release.log`); warnings = the same 3 pre-existing
(`bindings.rs:884/905`, `observer.rs:215`).

- Battery: default **1546/0**, realtext **1566/0**, nodefault
  **1546/0**, stub **52/0**, TND **73/47**, fuzz **2000/2000**
  (slowest 10,166 µs #0), M11 ✓✓, cross-check **4783/47**.
  Deltas vs M117 are exactly +2/+2/+2 = the 2 new engine
  tests. No flakes in any phase this run.
- Regressions: **133/133 as-run** (the new gate rides the
  `puppeteer-*.mjs` glob; probes 11/11 both drivers inside
  the glob).
- Raw **12/12**, Gate 3 **23/23**, probes **11/11 both
  drivers** (inside the regression glob), old probe **3/3
  as-run** (example 992 ms, hackernews 1,418 ms, wikipedia
  8,345 ms, innerText 109,512, textContent 146,729).
- Suite: regressions 132 → **133**; engine tests 1546 (+2).

## §6. Follow-ups (named, not authorized — the rest of the chain)

- Onload unification, worker realms (worker
  `importScripts` / module workers share this loader
  question — the per-realm loader proven here is what a
  worker realm would reuse), sync delivery, combined
  CDP+BiDi server (the rest of the chain).
- Import maps, cross-origin modules (still unsupported).
- `import()` referrer from BiDi-evaluated scripts: no gap
  found — the relative-URL import from both main and sandbox
  evaluates works via the document-URL fallback (§2.2(2)).

## §7. [PARENT — verified 2026-11-22 ~09:01 WIB]

**Verdict: DONE, verified independently. Probe-only — zero
engine change, as the plan allowed.**

### §7.1 Probe audit — the mechanism is as claimed

- Both new tests live inside `mod tests` in
  `crates/veyra-js/src/runtime.rs` (`:4258`), at :5567 and
  :5638. No production code changed: the only modified file
  in the repo is the test module in `runtime.rs`, plus the
  new gate script, the plan, and this eval doc (verified by
  inspection — the repo has no git, so the check is the
  test-module confinement + the build warnings being
  unchanged).
- The per-realm loader shape from the plan §1 audit holds:
  `new` and `new_sandbox` each build a fresh
  `VeyraModuleLoader` (`runtime.rs:1815/1840`), so the
  `parsed` cache is per-runtime. The probes are the first
  evidence that the shape actually behaves per-realm.
- The eval's §2.3 honesty note is correct: a direct
  cross-realm `===` on the two namespace objects is not
  observable (a namespace cannot be passed across realms
  for comparison). The proof is the observable consequences
  (body-once-per-realm, mutation isolation) plus the
  Rust-level `assert_ne!` in §2.1 — which the parent
  re-ran, not just read.

### §7.2 Parent tallies — identical to the builder's

- Builds debug + release: exit 0; warnings = the same 3
  pre-existing (`bindings.rs:884/905`, `observer.rs:215`).
- Engine tests `module_identity`: **2/2** on the parent's
  own run (0.18 s).
- Gate `puppeteer-module-identity-bidi.mjs`: **5/5 exit 0**
  on the parent's own run (main-import x=1 runs=1,
  sandbox-import x=1, body-once-per-realm sbx=1 main=1,
  mutation-isolated main=42 sbx=1, same-realm-identity
  same=true runs=1).
- Battery: default **1546/0**, realtext **1566/0**,
  nodefault **1546/0**, stub **52/0**, TND **73/47**, fuzz
  **2000/2000** (slowest 10,346 µs #0), M11 ✓✓ (both hash
  tests ok), cross-check **4783/47**. Deltas vs M117 are
  exactly +2/+2/+2 = the 2 new engine tests. No flakes in
  any phase.
- Regressions: **133/133 as-run** (probes 11/11 both
  drivers inside the glob). Raw **12/12**, Gate 3 **23/23**,
  old probe **3/3 as-run** (example 1,176 ms, hackernews
  761 ms, wikipedia 8,159 ms, innerText 109,512,
  textContent 146,731).
- Suite: regressions 132 → **133**; engine tests 1546 (+2).

### §7.3 Deviations

None. The plan's §2.2(5) referrer question is answered,
not deferred: the relative-URL import from both main and
sandbox evaluates works via the document-URL fallback
(gate assertion (2)).

### §7.4 Process notes

- The parent's first battery run was killed by a VM
  restart at `START default` (04:31:35) — no phase
  completed, no tally taken from it. Re-run from scratch;
  tallies are from the complete re-run only. (This is the
  second VM-restart kill in this chain — M117's
  regressions run died the same way.)
- Builder logs: `~/workspace/m118-logs/`; parent logs:
  `~/workspace/m118-logs-v/`. All four drivers copied,
  `L=` updated in every one, diffs show only the `L=` line.
- No COMPATIBILITY change: zero engine behavior change
  (same rule as M116).
