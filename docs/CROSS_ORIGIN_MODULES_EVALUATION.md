# M137 — EVALUATION: cross-origin modules (remove the loader's same-origin gate)

## §0. Summary

Sixth and LAST of the six-DEFERRED chain (El 2026-11-23 17:44 "Gas
semua"): M132 classList ✓ → M133 firstElementChild ✓ → M134
navigator.userAgent/platform ✓ → M135 import.meta.resolve ✓ →
M136 import maps ✓ → **M137 cross-origin modules**. When this
milestone is verified, the chain closes and the choice opens again.

The module loader's same-origin gate (`loader.rs:240-246`) is
deleted. The resolved absolute URL now goes to the fetch hook
exactly as a same-origin URL does, with NO CORS checks
(deliberate deviation, §5.1 — same class as M81/M83).
`fetch()`/XHR stay same-origin-only (their own policy, untouched).
The change is six lines removed, one comment block added, plus a
stale module-doc bullet corrected.

- Gates: **8/8 BiDi, 8/8 CDP**, first run on the fixed tree (after
  a fixture bug was fixed — §4.3).
- Negative control (corrected gate): **0/8 both** — after TWO gate
  corrections, both recorded here (§4.1, §4.2, M112 precedent).
  The plan's gate as written scored 3/8 on the unmodified tree.
- Engine tests: **5 new** runtime tests (all pass), **2 reworked**
  (the two tests that pinned the old failure, honestly updated —
  §3.2). Battery delta +5 on the js phases, +0 on stub.
- jscompat: **75/0/0 both paths** — the DEFERRED list EMPTIES:
  zero deferred, zero fails, for the first time.
- Results-doc row 59 DEFERRED → PASS (M137), DEFERRED-list row 194
  removed; matrix row 98 note corrected.

## §1. Problem and evidence

### §1.1 The audit (done before any engine change)

- The ONLY cross-origin block for module imports was
  `crates/veyra-js/src/loader.rs:240-246` in
  `load_imported_module`: after `resolve_specifier` succeeded, a
  cross-origin absolute URL was rejected with `TypeError:
  cross-origin module import not supported: {abs}`.
- The message was pinned NOWHERE except the plan doc: a grep over
  `crates/` and `docs/` found it only at `loader.rs:243` and in
  the plan — safe to delete. (Two tests pinned the BEHAVIOR, not
  the message — see §3.2; both were reworked, not weakened.)
- The engine's module fetch hook (`engine-api/lib.rs:1704`,
  `set_module_fetch_hook`) fetches via the resource loader with
  `ResourceKind::Script`, NO origin check.
- Entry modules (`<script type="module" src>`) go through
  `collect_resources` → batch 1 → `script_sources` — also no
  origin gate, only the MIME gate. **Entry modules were NEVER
  gated** — proved live by the negative control (§4.2): the
  plan's check 7 (bare cross-origin entry load) passed 1/8 on
  the unmodified tree.
- `veyra-resource/src/loader.rs:1188,1192` is a MIME gate, not an
  origin gate: a Script is allowed if the media type is a script
  type OR the media type is empty AND the URL is same-origin —
  so a cross-origin module served with an EMPTY content-type is
  `BadContentType`. Gate servers MUST serve `text/javascript`
  (both M137 gates do, as does the jscompat fixture server,
  which maps `.mjs` to `text/javascript`).
- `fetch()`/`XHR` stay same-origin-only (`bindings.rs:5017,5509`;
  `fetch()` cross-origin rejects with `TypeError: cross-origin
  fetch not supported`). jscompat (F) row 114 PASS must stay
  PASS — it does (75/0/0 both, §6).
- No CORS anywhere in the repo. M137 Tier 1 loads cross-origin
  modules WITHOUT CORS checks — deliberate, recorded deviation
  (§5.1), same class as M81/M83; real CORS is a separate
  milestone. The gate asserts NO CORS behavior.
- `same_origin` (`loader.rs:61`, pub, scheme+host+effective port)
  other callers: `crates/veyra-engine-api/src/lib.rs:3154` in
  `create_worker` (Worker constructor — OUT of scope, left
  alone). The helper is KEPT, as the plan required.

## §2. Design

### §2.1 What shipped

- Delete the `same_origin` rejection in `load_imported_module`
  (`loader.rs:240-246`) and replace it with an M137 comment
  block stating the rule: the resolved URL goes to the fetch
  hook; no CORS; `fetch()`/XHR stay same-origin-only; the
  parsed-module cache (keyed by absolute URL) dedupes
  cross-origin modules correctly.
- Correct the stale module-doc bullet in `loader.rs:18-23`
  ("Same-origin only … fails, fail closed") to the M137 rule.
- No change to `resolve_specifier`, import maps,
  `import.meta.resolve`, the parsed-module cache, module
  identity (M118), or per-realm isolation (M111/M118).

### §2.2 What M137 must NOT touch (verified untouched)

- `fetch()`/XHR same-origin policy — `bindings.rs` untouched;
  the boundary is asserted by the pre-existing runtime test
  `fetch_cross_origin_rejects_with_type_error`
  (`runtime.rs:5353`, still passing) and by jscompat row 114.
- The module fetch hook is shared with the `fetch()` path only
  in the sense that both go through the resource loader; the
  change is scoped to the module path (the loader's
  `load_imported_module`), so no scoping work was needed.
- Workers: they share the same `VeyraModuleLoader`, so worker
  modules get cross-origin loading for free — recorded, not
  built (§5.2, same shape as M135 §5.3).

## §3. Implementation

### §3.1 Files changed

| File | Change |
|---|---|
| `crates/veyra-js/src/loader.rs` | Gate deleted (`:240-246` → M137 comment block); module-doc bullet corrected (`:18-23`). `same_origin` kept. |
| `crates/veyra-js/src/runtime.rs` | 5 new tests + 1 rework (§3.2). |
| `crates/veyra-engine-api/tests/modules.rs` | 1 rework (§3.2). |
| `crates/veyra-bidi/tests/client/puppeteer-cross-origin-modules-bidi.mjs` | New gate, 8 checks (BiDi). |
| `crates/veyra-devtools/tests/client/playwright-cross-origin-modules.mjs` | New gate, 8 checks (CDP). |
| `tests/jscompat-fixtures/cross-origin-lib.mjs` | New fixture (`export const v = 'x-origin-ok'`). |
| `tests/jscompat-fixtures/module-loading.html` | New `<div id="xorigin">unset</div>` marker. |
| `crates/veyra-bidi/tests/client/jscompat-bidi.mjs` | Second fixture server + (B) check (§3.3). |
| `crates/veyra-devtools/tests/client/jscompat-cdp.mjs` | Second fixture server + (B) check (§3.3). |

### §3.2 Engine tests (5 new, 2 reworked — battery delta +5)

New, all in `veyra-js --lib runtime` (module-hook harness,
second origin stubbed in the hook map):

1. `module_cross_origin_import_loads` — import of
   `https://other.com/x.js` loads, export reads back
   (`'x-ok'`); the hook was called exactly once, for the
   cross-origin URL.
2. `module_cross_origin_transitive_import_loads` —
   `other.com/mid.js` imports `./leaf.js` (relative to the
   cross-origin module itself); composed value
   `'mid-leaf-ok'`.
3. `module_cross_origin_missing_fails_through_fetch_error`
   — import of a missing cross-origin URL fails with the
   hook's error (`could not find module …`), message does
   NOT contain "not supported".
4. `module_cross_origin_import_map_entry_loads` — M136 +
   M137 composition: map entry `"x-lib"` →
   `https://other.com/x.js` loads through the bare import
   AND through `import.meta.resolve`.
5. `module_cross_origin_import_meta_url` — a cross-origin
   module's `import.meta.url` is its own cross-origin URL
   (mirrors gate check 5).

Reworked (behavior genuinely changed — honest updates, no
weakening):

- `module_cross_origin_and_bad_scheme_fail` (runtime.rs) →
  `module_bad_scheme_fails`: the cross-origin half moved out
  to test 1 above; only the `veyra:internal` half stays (still
  `unsupported module scheme`).
- `module_cross_origin_import_fails_closed` (engine-api
  `tests/modules.rs:169`) →
  `module_cross_origin_unreachable_fails_closed`: the import
  of `http://127.0.0.1:9/other.js` (nothing listens on port 9)
  now goes to the hook and fails with the FETCH error, never
  with "cross-origin"; the classic script still runs and the
  page continues. The assertion is now "a script error exists
  with a non-empty message that does NOT contain
  'cross-origin'".

The plan's §3.3 also required a runtime test asserting
`fetch()` cross-origin still rejects. That test ALREADY
exists — `fetch_cross_origin_rejects_with_type_error`
(`runtime.rs:5353`, asserts the TypeError AND that the hook
was never called) — so no new test was written for it; it
still passes (battery, §6).

### §3.3 Fixture + jscompat

- Second local HTTP server on another random port in both
  `jscompat-bidi.mjs` and `jscompat-cdp.mjs`, serving the same
  fixture dir (`xurl(name)` pattern, closed in `finally`).
  A different port IS a different origin per `same_origin`.
- New fixture `cross-origin-lib.mjs`
  (`export const v = 'x-origin-ok'`).
- The (B) check is driven from the page realm via `evaluate`:
  the fixture HTML is static, so the second origin's port
  cannot be baked into it. `page.evaluate` runs a dynamic
  `import(u)` in the page (classic script) and writes the
  marker `#xorigin` — the same `.then`/`.catch` shape as
  `browser-apis.html`. `check('(B) cross-origin modules',
  xoriginText === 'xorigin:x-origin-ok', …)`.
- Both jscompat scripts: **75/0/0** — the deferred line is gone
  from both, the DEFERRED list is empty.

## §4. Gates

### §4.1 First correction (plan's §4 escape hatch + M112 precedent)

The plan's gate as written scored **3/8 on the unmodified
tree** (both drivers, exit 1):

- Checks 1, 2, 3, 4, 6 FAILED with `TypeError:
  "cross-origin module import not supported: …"` (the gate
  works).
- Check 5 (`fetch()` boundary) PASSED — by design, as the plan
  anticipated.
- Check 7 (bare cross-origin entry load) PASSED — the entry
  module was NEVER gated (§1.1).
- Check 8 (same-origin control) PASSED — by design.

Decision, recorded BEFORE the fixed-tree run: replace all
three with discriminating checks; the `fetch()` boundary
moves to the engine test (§3.2 — the plan's §3.3 already
required it there). Same-origin imports are covered by the
M10 engine tests, jscompat (B), and the regressions suite,
so no same-origin control is needed in this gate.

- New 5: a cross-origin module's `import.meta.url` is its
  cross-origin URL.
- New 7: the cross-origin entry module imports a RELATIVE
  cross-origin module (`./xleaf.js`), asserting
  `window.__entry === 'entry-leaf-ok'`.
- New 8: an import-map PREFIX entry (`'x/'` → second origin)
  pointing cross-origin loads (`x/sub.js` → `'xsub-ok'`).
  New fixtures `/url.js` and `/sub.js`; the import map gains
  the `'x/'` prefix entry; the now-unused `MAIN_MODULES`
  fixture was removed.

### §4.2 Second correction (the referrer-relative subtlety)

The corrected gate scored **1/8** on the unmodified tree
(both drivers): only new check 7 passed. The reason is
correct behavior, not a gate hole: the origin check is
referrer-relative, and a relative import from a cross-origin
entry module is same-origin relative to THAT module itself
— so `./xleaf.js` from the entry module on the second origin
loads even on the old tree.

Decision, recorded BEFORE the fixed-tree run: the entry
module now imports an ABSOLUTE URL on the MAIN origin
(`/entry.js` is served dynamically by the second-origin
server with the main origin embedded — the main server
listens first, then `mainOrigin` is set). That import is
cross-origin relative to the entry module, so the old tree
blocks it and the fixed tree loads it — while the check
still covers cross-origin entry modules end to end
(`window.__entry === 'entry-abs-ok'`).

### §4.3 Negative control, corrected gate: 0/8 both

After the two corrections, the negative control is **0/8
BiDi, 0/8 CDP**, exit 1, on the unmodified tree
(`gate-bidi-negctl3.log`, `gate-cdp-negctl3.log`). All eight
checks now discriminate.

### §4.4 Fixed-tree gate: 8/8 both

First fixed-tree run scored **7/8 both** — check 2 failed
with `SyntaxError: lexical name 'v' declared multiple times
at line 1, col 1`. That was a bug in MY fixture, not the
engine: `xmid.js` had `import { v } from './xleaf.js'` AND
`export const v = 'mid-' + v` in the same module — a
duplicate lexical declaration, which Boa correctly rejects.
(The runtime transitive test already had the correct shape:
`export const w`.) Fixed by aliasing the import
(`import { v as leaf } …; export const w = 'mid-' + leaf;`)
and reading `m.w` in the probe, in both gate scripts.

Re-run: **8/8 BiDi, 8/8 CDP**, exit 0
(`gate-bidi.log`, `gate-cdp.log`).

## §5. Deviations

### §5.1 No CORS for module fetches (deliberate, recorded)

Per WHATWG HTML, module scripts are fetched with CORS mode
(the response needs `Access-Control-Allow-Origin`). Veyra has
NO CORS implementation, and building one is a separate,
bigger milestone (response-header parsing, preflight,
credentials mode — none of which exist). M137 Tier 1 loads
cross-origin modules WITHOUT CORS checks: any `http(s)` URL
the hook can fetch, loads. This is a deliberate, recorded
deviation in the same class as M81's sync-XHR throw and
M83's exclusions — NOT a hidden gap. The gate asserts NO
CORS behavior. Real CORS is a separate milestone.

### §5.2 Workers get cross-origin modules for free (observed, not built)

Workers share the same `VeyraModuleLoader`
(`BoaRuntime::new_worker`, `runtime.rs:2073`), so a worker's
module imports now load cross-origin too — same shape as
M135 §5.3 (workers got `resolve` for free) and M136 §5.5
(workers get no import maps). No worker-specific work was
done; no worker gate was added.

### §5.3 Still open (NOT this milestone)

- The M132 §7.7 results-doc headline re-baseline (headline +
  §J narrative stay the 2026-11-22 snapshot; rows updated in
  place).
- The M135 §5.4 0-arg `import.meta.resolve()` WebIDL arity
  message.
- The M136 §7 parent-found deviation (`null`-valued import-map
  prefix keys do not block).

## §6. Tallies (builder)

- Builds: debug **27.12 s** exit 0; release **4m 11 s** exit 0.
  Warnings: 3, all pre-existing (`bindings.rs:920,941`,
  `observer.rs:215` — "variable does not need to be
  mutable"); 0 new.
- Gates: **8/8 BiDi, 8/8 CDP** (fixed tree); negctl (corrected
  gate) **0/8 both**; negctl (plan's gate as written) 3/8 both
  → corrected 1/8 both → corrected 0/8 both (§4).
- Engine tests: **5 new** + 2 reworked, all pass
  (`module_cross_origin_*` 5/5, `module_bad_scheme_fails` 1/1,
  `module_cross_origin_unreachable_fails_closed` 1/1).
- jscompat: **75/0/0 both** (BiDi exit 0, CDP exit 0) —
  DEFERRED list empty.
- Battery: default **1620 passed / 1 failed**, realtext **1641/0**,
  nodefault **1621/0**, stub **63/0**, true-nodefault **73/47**,
  fuzz **2000/2000, 0 panics** (slowest 19,231 µs #0), M11 style +
  geometry **1/1 each** (hashes hold — M11 ✓✓). Cross-check
  **5018/47 as-run, 5019/47 effective**. Delta vs M136 (+5 new
  runtime tests, in the 3 js phases): default total 1616 → 1621,
  realtext 1636 → 1641, nodefault 1616 → 1621, stub 63 → 63,
  TND 73/47 unchanged (failure names byte-identical to M136).
  The single default failure is the KNOWN flake
  `m12_probe_layouts_stay_out_of_phases` (hit the M133
  builder's battery and the M135 parent's realtext); isolated
  re-run **1/1 PASS**, so the battery is effective-clean.
- Regressions: **165/166 as-run → 166/166 effective**. The one
  as-run failure is `playwright-wikipedia.mjs` — the KNOWN
  Wikipedia gate flake (debug binary, 10 s goto timeout);
  proof run (30 s cap + release binary, diff-verified,
  script deleted): exit 0, goto **5,257 ms**, bodyChars
  146,803 (`wiki-proof.log`). The two new M137 gates run inside
  the regressions via the globs: 8/8 both.
- Raw: **16/16**. Gate 3: **23/23**.
- Probes: **11/11 BiDi, 11/11 CDP** (firstFailure null on all
  11 sites both drivers; no transient this run).
- Old probe: **3/3 as-run** (Wikipedia goto 9,464 ms,
  screenshot 23,673 bytes, textContent 146,806, innerText
  109,530 — baselines hold).

## §7. Parent verification

- **Code read (own).** `loader.rs:240-246` — the
  `same_origin` rejection is GONE; the resolved absolute
  URL goes straight to the fetch hook, with the M137
  comment block stating the rule (no CORS, `fetch()`/XHR
  stay same-origin-only, cache keyed by absolute URL).
  The module-doc bullet (`:18-23`) is corrected to the
  M137 rule, including the referrer-relative note (a
  cross-origin entry module may import from its own
  origin). `same_origin` is kept: its remaining callers
  are `create_worker` (`engine-api/lib.rs:3154`, out of
  scope, left alone), the loader's own unit tests, and
  the resource MIME gate (`veyra-resource/src/loader.rs:
  1188,1192` — empty content-type + same-origin rule;
  the builder's §1.1 note that a cross-origin module
  served with an EMPTY content-type is `BadContentType`
  is consistent with that code, and both gates serve
  `text/javascript`). No change to `resolve_specifier`,
  import maps, `import.meta.resolve`, the cache, or
  per-realm isolation — confirmed by reading the gate
  site and the surrounding function.
- **Tests read (own).** The 5 new runtime tests are real
  cases (hook stubbed with a second origin; the
  transitive test composes `'mid-leaf-ok'`; the missing-
  URL test asserts the fetch error and that the message
  does NOT contain "not supported"; the import-map test
  exercises both the bare import AND `import.meta.
  resolve`). The 2 reworks are honest: `module_bad_
  scheme_fails` keeps only the `veyra:internal` half
  (still `unsupported module scheme`); `module_cross_
  origin_unreachable_fails_closed` now asserts a script
  error exists with a non-empty message NOT containing
  'cross-origin' — the behavior genuinely changed, the
  assertion tracks the new behavior. No test weakening.
- **Gate corrections accepted (§4.1, §4.2).** The plan's
  gate scored 3/8 on the unmodified tree — checks 5
  (`fetch()` boundary) and 8 (same-origin control) pass
  by design, and check 7 (bare entry load) passed because
  entry modules were NEVER gated (the audit §1.1 proves
  it: `collect_resources` → batch 1 has no origin gate,
  only the MIME gate). The builder replaced all three
  with discriminating checks BEFORE the fixed-tree run,
  moved the `fetch()` boundary to the engine test the
  plan already required there, and the second correction
  (relative → absolute import from the entry module) is
  the referrer-relative subtlety stated correctly: a
  relative import from a cross-origin module is
  same-origin relative to THAT module. The corrected gate
  is 0/8 on the old tree — every check discriminates.
  The fixture bug (§4.3, duplicate lexical `v` in
  `xmid.js`) was a builder fixture error Boa correctly
  rejected, fixed by aliasing — not an engine issue.
- **Builds (own):** debug exit 0 (29.30 s), release exit
  0 (2m 29 s). My build logs kept only the final line, so
  the 3-warning count (builder: all pre-existing) is NOT
  re-verified by me — recorded, not claimed.
- **Gates (own runs, fixed tree):** BiDi **8/8**, CDP
  **8/8**, exit 0.
- **Negative control (builder's logs, read in full):**
  plan's gate **3/8 both** → first correction **1/8
  both** → corrected gate **0/8 both**. The 0/8 logs show
  every check failing with the old `TypeError:
  "cross-origin module import not supported: …"` (checks
  1–6, 8) or `window.__entry=null` (check 7). The gate
  discriminates.
- **Engine tests (own):** the 5 new `module_cross_origin_*`
  tests **5/5**; reworked `module_bad_scheme_fails` 1/1
  and `module_cross_origin_unreachable_fails_closed` 1/1.
- **Battery (own, `m137-logs-v/`):** **1621/1641/1621/63
  CLEAN as-run**, TND **73/47** (the 47 failed names are
  the same SET as M136 — order differs, which is
  execution order, not a change), fuzz **2000/2000**
  (slowest 12,989 µs #0), M11 style ✓ + geometry ✓,
  cross-check **5019/47**. Deltas vs M136 (+5/+5/+5/+0)
  are exactly the 5 new tests (stub +0 = the new tests
  all need the `js` feature, as named in §3.2). Mine is
  CLEAN as-run where the builder's was 5018/47 as-run
  (the `m12_probe_layouts_stay_out_of_phases` flake did
  not recur in my run).
- **Regressions (own):** **166/166 CLEAN as-run**, exit 0
  — first attempt, no Wikipedia flake this time (the
  builder's 165/166 as-run needed the proof run; mine
  did not).
- **Raw (own):** **16/16**, exit 0. No worker-realms
  listing flake — still two data points (M129 + M133).
- **Gate 3 (own):** **23/23**, exit 0.
- **Probes (own):** modern probe BiDi **11/11**, CDP
  **11/11 as-run** (no nextjs.org transient this run).
  Old probe **3/3 as-run** (Wikipedia goto 8,847 ms,
  screenshot 23,673 bytes, textContent 146,806, innerText
  109,530).
- **jscompat (own):** **75/0/0 both**, exit 0. The
  DEFERRED list is EMPTY — zero deferred, zero fails,
  for the first time.
- **Verdict:** M137 DONE. The six-DEFERRED chain CLOSES.
  No gate correction beyond the recorded §4.1/§4.2
  corrections (both made before the fixed-tree run, M112
  precedent), no test weakening, no plan premise
  overturned. The one thing the chain does NOT close:
  CORS — M137 loads cross-origin modules with NO CORS
  checks, a deliberate recorded deviation; real CORS is
  a separate milestone (riset harian 2026-11-24 mapped
  it: an arc, not a small step — `Origin` header never
  sent, no safelist predicate, no preflight cache,
  `fetch()` init has no `mode`/`credentials`).

## §8. Logs

`~/workspace/m137-logs/`: `gate-bidi-negctl.log` (plan's gate,
3/8 BiDi), `gate-cdp-negctl.log` (plan's gate, 3/8 CDP),
`gate-bidi-negctl2.log` / `gate-cdp-negctl2.log` (first
correction, 1/8 both), `gate-bidi-negctl3.log` /
`gate-cdp-negctl3.log` (corrected gate, 0/8 both),
`gate-bidi.log` / `gate-cdp.log` (fixed tree, 8/8 both),
`jscompat-bidi.log` / `jscompat-cdp.log` (75/0/0 both),
`run-battery.sh` / `run-regressions.sh` / `run-raw.sh` /
`run-gate3.sh` (copied from `m136-logs-v/`, `L=` updated in
all four, diffed — only the `L=` line differs),
`battery-*.log`, `fuzz.log`, `regressions-run.log`
(165/166 as-run, 166/166 effective),
`reg-bidi-puppeteer-cross-origin-modules-bidi.mjs.log` /
`reg-playwright-cross-origin-modules.mjs.log` (8/8 both),
`reg-playwright-wikipedia.mjs.log` (known flake),
`wiki-proof.log` (exit 0, goto 5,257 ms, bodyChars 146,803),
`raw-run.log` (16/16), `gate3-run.log` (23/23),
`probe-bidi.log` / `probe-cdp.log` (11/11 both),
`old-probe.log` (3/3 as-run).
