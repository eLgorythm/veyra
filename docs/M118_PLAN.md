# M118 Plan — Module namespace identity across realms

## §0. Summary

**Question:** when the same ES module is imported in two realms
(main vs a sandbox, or two sandboxes), are the module namespace
objects distinct, and does the module body run once per realm —
as the spec requires (each realm has its own module map)?

**Status: UNPROBED.** No test in the repo imports the same
module in two realms and compares. The structure *looks*
per-realm correct (see §1), but nothing proves it. This
milestone is **probe first, fix only what the probes show
broken** — if the probes pass as-is, it closes as a probe-only
verdict (M99/M116 shape) with the probes kept as permanent
regressions. Do NOT change the engine to pass a probe, and do
NOT "fix" a correct per-realm split into a shared one (or vice
versa) without a spec citation.

Eval doc to write: `docs/MODULE_IDENTITY_EVALUATION.md`
(§§0–6 yours; §7 is the parent's).

## §1. Parent audit (verified from the code, 2026-11-22)

- `VeyraModuleLoader` (`crates/veyra-js/src/loader.rs:148`)
  holds `parsed: RefCell<HashMap<String, Module>>` — a
  per-loader cache of parsed modules by absolute URL.
  `load_imported_module` returns the cached `Module` for a
  known URL (so cycles terminate and a second import in the
  SAME realm reuses the same instance).
- Each runtime builds its OWN loader: `BoaRuntime::new`
  (`runtime.rs:1815`) and `BoaRuntime::new_sandbox` (`:1840`)
  each call `VeyraModuleLoader::new(state.clone())`. So the
  module map is per-runtime, not shared — on paper, main and
  sandbox each parse their own `Module` and get distinct
  namespace objects. **Unproven by any test.**
- Entry modules: `BoaRuntime::eval_module_cached`
  (`runtime.rs:2796`) reuses the loader cache by URL;
  `run_module` (`:2906`) links + evaluates. The executor
  dispatches module entries per entry (`executor.rs:400/402`).
- The module fetch hook comes from `SharedDocState`
  (`loader.rs` `fetch_hook`) — shared across runtimes, which
  is fine: the fetch is shared, the parsed module is not.
- What the audit did NOT find: any code that hands a `Module`
  or a namespace object from one runtime to another; any test
  that imports one URL in two realms; any handling of
  `import()` issued from a BiDi-evaluated script in a sandbox
  (referrer falls back to the document URL — see `referrer_url`,
  `loader.rs` ~:110).
- Out of scope: import maps (not supported), cross-origin
  modules (rejected — `same_origin` check in the loader),
  dedicated-worker realms (separate chain item), `javascript:`
  URLs.

## §2. Probe first (mandatory — before any engine change)

Write the probes, run them, record the results in the eval
(§2) with logs. Only then decide whether anything needs
fixing.

### §2.1 Engine-level probe (new tests, `runtime.rs` near :5537 or a new test file)

Same module source + URL evaluated via `eval_module_cached`
in the main runtime and in a sandbox runtime
(`BoaRuntime::new_sandbox` on the same shared doc state).
Assert:

1. **Distinct namespaces:** the namespace object from the
   main evaluation is NOT the same object as the one from the
   sandbox evaluation (compare by identity, not by value).
2. **Body runs once per realm:** a module whose top level
   increments a counter runs exactly once per realm (counter
   reads 1 in main, 1 in sandbox — 2 total, not 1 and not 3).
3. **Mutable state is isolated:** mutating an exported mutable
   binding (`export let x`) in one realm is invisible in the
   other realm.
4. **Same-realm identity (control):** evaluating the same URL
   twice in the SAME runtime returns the SAME namespace and
   does NOT re-run the body (the existing test at
   `runtime.rs:5537` covers the counter half; add the
   identity half).

### §2.2 BiDi gate (new, `puppeteer-module-identity-bidi.mjs`, kept as a permanent regression)

Drive a real server with Puppeteer BiDi. A page that loads a
module (local HTTP fixture serving `m.js` with a side-effect
counter + an exported mutable binding). Then:

1. Main realm: `await import('<m.js URL>')` → namespace N1.
2. Sandbox realm (a `createRealm` sandbox, or
   `script.evaluate` with a `sandbox` target): `await import`
   of the SAME URL → namespace N2.
3. Assert the OBSERVABLE consequences of distinct
   namespaces (a direct cross-realm `===` is not
   observable — a namespace object from one realm cannot be
   passed into the other realm for comparison, so do not
   fake it): the side-effect counter ran once per realm, and
   a mutation of the exported binding in one realm does not
   show in the other realm's read of the same export.
4. Same-realm control: `await import()` twice in the main
   realm → same namespace (`===` true), body ran once.
5. Dynamic `import()` from a sandbox evaluate works at all
   (no `cross-origin` / referrer error on a same-origin URL).

If any probe FAILS, that failure is the milestone's work:
fix the engine so the probe passes, with the spec rule cited
in the eval. If all probes PASS, the milestone closes with
zero engine change and the probes stay as the regression
proof.

## §3. What may change (only if §2 finds a real break)

- The module cache / loader wiring, or the executor's
  realm routing for module entries — only the part the
  failing probe implicates, with a spec citation.
- Nothing else. In particular: do NOT touch `run_scripts`
  order (M115), the owner-tag (M117), or the sandbox
  lifecycle (M111).

## §4. Gates (§5 of the eval)

- New BiDi gate `puppeteer-module-identity-bidi.mjs` (§2.2),
  exit 0, kept as a permanent regression (regressions
  132 → 133).
- New engine tests (§2.1); `runtime.rs` module tests grow
  accordingly.
- No CDP-side gate is required (module identity is an
  engine property, observable identically over CDP); note
  that in the eval.

## §5. Verification tallies (expected)

- Builds debug + release: exit 0; warnings = the same 3
  pre-existing (`bindings.rs:884/905`, `observer.rs:215`).
- Battery: default **1544**, realtext **1564**, nodefault
  **1544**, stub **52** (plus exactly the new engine-test
  delta, if any), TND **73/47**, fuzz **2000/2000**, M11 ✓✓,
  cross-check **4777/47** + the same delta.
- Regressions **132 → 133** (the new gate), raw **12/12**,
  Gate 3 **23/23**, probes **11/11** both drivers, old probe
  **3/3** as-run.
- Suite: regressions 132 → 133.

## §6. Follow-ups (named, not authorized)

- Dedicated-worker realms (next chain item after onload
  unification — worker `importScripts` / module workers
  share this loader question).
- Import maps, cross-origin modules (still unsupported).
- `import()` referrer from BiDi-evaluated scripts (if §2.2(5)
  shows a referrer gap, name it here rather than fixing
  silently).

## §7. [PARENT — to be written by the parent agent]

## §8. Logs

- Builder logs: `~/workspace/m118-logs/` — NEVER in
  `m118-logs-v/`.
- Parent logs: `~/workspace/m118-logs-v/`.
- Copy ALL suite drivers from `~/workspace/m117-logs-v/` and
  update the hardcoded `L=` in EVERY one to
  `~/workspace/m118-logs` (builder) / `~/workspace/m118-logs-v`
  (parent) FIRST, then diff all of them against the previous
  milestone's before the first run.
- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates. Run suites
  SEQUENTIALLY; never start a second full cargo run beside a
  live one. All workspace battery runs use `--no-fail-fast`.
