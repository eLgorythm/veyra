# M135 — EVALUATION: `import.meta.resolve(specifier)`

## §0. Summary

Fourth of the six-DEFERRED chain (El 2026-11-23 17:44 "Gas semua"):
M132 classList ✓ → M133 firstElementChild ✓ → M134
navigator.userAgent/platform ✓ → **M135 import.meta.resolve** →
M136 import maps → M137 cross-origin modules. No choice opens
between milestones; the choice opens again only after M137.

`import.meta.url` exists since M10; `import.meta.resolve` did
not — Boa 0.22.0 provides no `resolve` on the import.meta
object, and Veyra deliberately left it absent (`loader.rs:30-32`:
"stays absent, never faked"). M135 binds it: one native fn per
module, closing over that module's URL, calling the loader's
own `resolve_specifier`. Relative (`./`, `../`), root-relative
(`/`), and absolute `http(s)` specifiers resolve to the absolute
URL string; bare specifiers, non-`http(s)` schemes, and empty
specifiers throw `TypeError` with the resolver's message.
Resolution is syntactic only (WHATWG HTML Standard): no fetch,
no same-origin check.

Outcome: jscompat **73/0/2 both** — 73, not the plan's 72
(plan correction, §5.1: the (B) entry was a bare `deferred(...)`
line, not a passing check asserting absence, so converting it
to a check adds one pass); results-doc row 57 `import.meta.resolve`
DEFERRED → PASS (M135) and DEFERRED-list row 194 removed;
matrix row 100 stays PARTIAL (resolve yes, maps no — M136's half).

## §1. Problem and evidence

- `crates/veyra-js/src/loader.rs:30-32` (module doc, pre-M135):
  "`import.meta.url` is set to the module's absolute URL
  (`init_import_meta`). `import.meta.resolve` is NOT provided
  by Boa 0.22 — it stays absent (spike: `typeof` is
  `'undefined'`), never faked."
- `crates/veyra-js/src/runtime.rs:5824`
  `module_import_meta_url_and_no_resolve` PINNED the absence:
  `hasResolve = typeof import.meta.resolve` asserted
  `"undefined"`. Updated in this milestone (renamed, absence →
  presence + exact values), the M134 pattern — honest
  strengthening, never a weakening.
- `crates/veyra-bidi/tests/client/jscompat-bidi.mjs:274`
  (and `:277` in `jscompat-cdp.mjs`):
  `deferred('(B) import.meta.resolve', 'not provided
  (loader.rs:31; matrix row 100 PARTIAL)')`. The (B) section
  already probes `import.meta.url` via the fixture
  (`module-loading.html:12` sets `#meta` to
  `'meta-url:' + import.meta.url`).
- `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` row 57:
  `import.meta.resolve` DEFERRED; DEFERRED-list row 194.
  Headline + §J narrative stay the 2026-11-22 snapshot (the
  M132 §7.7 re-baseline follow-up is still open — NOT
  re-baselined in this milestone).
- `docs/TEST_CAPABILITY_MATRIX.md` row 100: `import.meta`
  PARTIAL (url yes, resolve no).

## §2. Design

### §2.1 Binding point

`resolve` is bound on the import.meta object inside
`init_import_meta` (`loader.rs:238`), next to the existing
`url` set — same `import_meta.set(..., false, context)` shape.
One function per module, closing over that module's URL (the
module path when it parses as a URL, else the document URL —
the loader's own referrer rule, `referrer_url`, not a new
one). If the module has no URL at all (no path that parses,
no document URL), `resolve` is still bound and throws
`TypeError` ("import.meta.resolve: no base URL for this
module") — there is nothing to resolve against. Pinned by
the new `module_import_meta_resolve_without_base_url_throws`
test (§3).

### §2.2 Semantics — WHATWG HTML Standard, `import.meta.resolve`

`import.meta.resolve(specifier)` returns the resolved URL as
a string. Resolution is **syntactic only**: it does NOT fetch,
and it does NOT enforce same-origin — a cross-origin absolute
URL resolves to its string fine; importing it still fails at
fetch time under the loader's same-origin policy (that failure
is M137's gate, not this milestone's). No origin check was
added to `resolve`. Failure → throw **`TypeError`**, carrying
the existing `resolve_specifier` error message verbatim
(`"bare specifier not supported (no import maps): …"`,
`"unsupported module scheme: …"`, `"empty module specifier"`).
The resolution rules ARE `resolve_specifier(referrer, specifier)`
(`loader.rs:74`) — the function the loader itself calls at
`loader.rs:207`. No new resolver was written.

### §2.3 Native-function construction — the GC-safety rule

The resolve function captures the module URL, a plain Rust
`Option<String>`. It follows the `make_native` precedent
(`bindings.rs:401-429`): `NativeFunction::from_closure` is
`unsafe` because Boa's GC does not trace closure bodies, and
the loader-local call carries a `// SAFETY:` comment in the
`make_native` wording — the closure captures exactly one
value, `Option<String>`, plain data, never a GC-managed value
(`JsValue`/`JsObject`/`JsString`). No URL is stashed on the
import.meta object as a hidden property, and `HostState` is
not captured (the loader has no business with it). The
`make_native` doc comment's count is updated: three
`from_closure` call sites in the crate now (`make_native`,
`make_native_id`, and this binding). Boa 0.22.0 offers no
non-capturing constructor that fits (the URL is per-module
data), so the capture shape is used, not the fallback —
the plan's preferred constructor does not exist here.

### §2.4 `resolve` is a plain function, not a getter

`typeof import.meta.resolve === 'function'`. It is built with
`FunctionObjectBuilder` (`.name("resolve").length(1)`), the
same shape as `native_fn` in `bindings.rs`. Extra arguments
are ignored; a non-string argument is converted with `ToString`
(`JsValue::to_string` — a `Symbol` argument throws `TypeError`
from the conversion itself, which is correct). A missing
argument converts like `undefined` (→ the bare-specifier
TypeError); this is a builder decision, recorded here, not a
plan requirement — the plan's test list has no 0-arg case.
The function is a plain data property (Boa default `set` —
same as `url`), writable / configurable; it is NOT an accessor.

### §2.5 Seam for M136 (import maps) — structure, don't build

The binding calls `resolve_specifier` and nothing else — the
resolution logic is NOT inlined in the native fn. M136 hooks
import-map lookup into `resolve_specifier` (or a thin wrapper
around it); a bare specifier still throws in M135. No map
lookup exists in this milestone.

### §2.6 Non-goals (all held)

Import maps (M136); cross-origin module FETCH (M137);
`import.meta.url` behavior (untouched — the `url` set is the
same three lines as before); `import()` (untouched); worker
`import.meta` (no worker-specific work added — but workers
share the same `VeyraModuleLoader`, see §5.3, so they get
`resolve` for free).

## §3. Implementation

1. `loader.rs`: `init_import_meta` now binds `resolve` after
   the `url` set (§2.1–§2.4). Module doc at `loader.rs:30-32`
   updated (resolve is now provided; bare specifiers still
   fail until M136). Imports extended: `NativeFunction` +
   `FunctionObjectBuilder`. `bindings.rs` `make_native` doc
   count updated (two → three `from_closure` sites).
2. Tests (`runtime.rs`, module harness):
   - Renamed `module_import_meta_url_and_no_resolve` →
     `module_import_meta_url_and_resolve`; asserts `url`
     exact, `typeof resolve === 'function'`,
     `resolve('./b.js')` → `http://example.com/b.js`,
     `resolve('../up.js')` → `http://example.com/up.js`,
     `resolve('/root.js')` → `http://example.com/root.js`,
     `resolve('https://other.com/x.js')` exact (syntactic
     only — §2.2; the test does NOT assert the import works),
     bare / `data:` / `javascript:` / empty all throw
     `TypeError` with the exact resolver messages (via a
     `throws()` helper in the module source).
   - New `module_import_meta_resolve_without_base_url_throws`:
     the harness COULD produce the case (`BoaRuntime::new_empty()`
     + `eval_module(…, "test")` — non-URL path, no document
     URL), and the test pins the `TypeError: …no base URL`
     throw. No faking was needed.
   - `resolve_specifier` unit tests (`loader.rs` tests module):
     no new cases — the error paths (bare, non-http scheme,
     empty) were already covered by
     `resolve_bare_and_bad_schemes_fail`.
   - **Test count: 1 renamed (net 0) + 1 new = battery delta
     exactly +1/phase** (M134 pattern: named, not discovered —
     §6 confirms 1601 → 1602 / 1621 → 1622).
3. Fixture + jscompat: `tests/jscompat-fixtures/module-loading.html`
   adds `#resolve`, set to
   `import.meta.resolve('./sibling.js')` (syntactic — no file
   needs to exist). Both `jscompat-bidi.mjs` and
   `jscompat-cdp.mjs`: the `:274` / `:277` deferred line is
   replaced by a `check('(B) import.meta.resolve', …)`
   asserting the exact resolved absolute URL
   (`resolve:http://127.0.0.1:${fixturePort}/sibling.js`).
   The (B) entry was a deferred, not a pass — jscompat goes
   72 → **73** passed, deferred 3 → 2 (§5.1).
4. Results doc: row 57 → PASS (M135); DEFERRED-list row 194
   removed. Matrix row 100 stays PARTIAL by plan decision
   (resolve yes, maps no); its note column
   ("`import.meta.resolve` absent") is now stale — left
   untouched per plan, M136 to fix (§5.2).

## §4. Gates

New gate scripts, one per driver (same shape as M132–M134):

- `crates/veyra-bidi/tests/client/puppeteer-import-meta-resolve-bidi.mjs`
- `crates/veyra-devtools/tests/client/playwright-import-meta-resolve.mjs`

8 checks each. The page's inline module script writes every
probe result into `#out` as JSON (each resolve call in its
own try/catch, so one throw cannot hide the others); the
driver polls `#out` until it is JSON, then asserts:

1. `resolve('./x.js')` exact (relative, same dir).
2. `resolve('../up.js')` exact (parent traversal).
3. `resolve('/root.js')` exact (root-relative).
4. `resolve('https://example.com/abs.js')` exact (absolute,
   cross-origin — syntactic only, §2.2).
5. Bare specifier (`'lodash'`) throws TypeError with the
   "no import maps" message.
6. Non-http scheme (`'data:text/javascript,…'`) throws
   TypeError with the "unsupported module scheme" message.
7. Empty string throws TypeError with the "empty module
   specifier" message.
8. `typeof import.meta.resolve === 'function'` AND
   `import.meta.url` unchanged by the milestone.

### §4.1 Negative control (REQUIRED, run live on the unmodified tree)

**0/8 both, first run, no gate correction.** The old tree
throws `TypeError: "not a callable function"` on every call
— checks 1–4 fail because no value is produced, and checks
5/6/7 fail BECAUSE the throw is the wrong one: each asserts
the error message carries the resolver's own wording, and
"not a callable function" contains none of it. The message
guards (the M132 lesson, applied proactively per the plan)
are proven necessary: a naive "throws TypeError" assertion
would have passed 5/6/7 vacuously on the old tree. Check 8
fails because `typeof` is `'undefined'`.

## §5. Deviations

### §5.1 jscompat is 73/0/2, not the plan's 72/0/2 — plan correction

The plan (§0, §3.3, §6) predicted jscompat "stays 72 passed"
by analogy with M132/M133. The analogy does not hold: in
M132 the classList (C) check and in M133 the
firstElementChild (D) check already existed as PASSes
asserting absence, so flipping them kept the count at 72.
Here the (B) `import.meta.resolve` entry was a bare
`deferred(...)` line — there was no check at all. Replacing
it with a `check(...)` adds one passing check: 72 → 73
passed, 0 failed, deferred 3 → 2, total items 75 unchanged.
Both drivers agree (73/0/2 BiDi and CDP, exit 0), and the
(B) check prints PASS on both. The plan's prediction was
wrong; the engine behavior is right.

### §5.2 Matrix row 100 note is now stale (left per plan)

Row 100 stays PARTIAL, as the plan requires — but its note
column still says "`import.meta.resolve` absent", which is
now false. The plan said "no capability-matrix row change",
so it was left untouched here; M136 touches row 100 anyway
(import maps) and should correct the note then.

### §5.3 Workers get `resolve` for free (observed, not built)

`BoaRuntime::new_worker` (`runtime.rs:2073`) installs the
same `VeyraModuleLoader` (`.module_loader(...)`), so worker
modules go through the same `init_import_meta` and get
`resolve` with no worker-specific work. Per plan §2.6 this
is recorded, not extended: no worker gate was added, and
the worker `document_url` is `None`, so worker modules
resolve against their own module path.

### §5.4 Missing-argument behavior (builder decision)

`import.meta.resolve()` with no argument converts like
`undefined` and throws the bare-specifier TypeError. The
plan does not specify a 0-arg case; Chrome throws a
WebIDL arity TypeError instead. The behavior is a TypeError
either way; the exact message is unpinned and untested.
If M136 or a later milestone wants the WebIDL arity message,
it is a one-line change in the native fn.

### §5.5 No other deviations

No plan premise was overturned beyond §5.1. No gate
correction, no test weakening. The `const d`
duplicate-lexical trap did NOT recur (no multi-evaluate
test was written this milestone).

## §6. Tallies (builder)

- **Builds:** debug + release `cargo build --offline`, exit 0
  (debug 34.23 s, release 2m 28 s; 3 pre-existing warnings
  in `veyra-js` lib — `bindings.rs:920,941`,
  `observer.rs:215`; none in new code. The lib-test run
  shows 5 warnings — the same 3 plus `intersection.rs:473`
  and `form.rs:955`, all pre-existing).
- **Engine tests:** `module_import_meta_url_and_resolve` +
  `module_import_meta_resolve_without_base_url_throws` 2/2
  (first run — including the no-URL case). No other test
  touched except the rename.
- **Gates (own runs, fixed tree):** BiDi **8/8**, CDP **8/8**,
  exit 0. Negative control (unmodified tree): **0/8 both**
  (first run, no gate correction — §4.1).
- **Battery (attempt 1, full run; ~38 min — loaded VM, each
  phase ~12 min vs ~4 min in M134):**
  **1602/1622/1602/52 CLEAN as-run**, TND **73/47**, fuzz
  **2000/2000** (slowest 10,803 µs #0), M11 style ✓ + geometry
  ✓, cross-check **4951/47**. Delta exactly **+1/phase**
  (the no-URL test; the renamed test is net 0). TND failed
  names byte-identical to M134.
- **Regressions: 162/162 CLEAN as-run**
  (`regressions-out.log`: `REGRESSIONS: pass=162 fail=0`).
  Both new gates **8/8 inside the run** (160 → 162 via the
  existing `puppeteer-*.mjs` / `playwright-*.mjs` globs).
  No Wikipedia flake.
- **Raw: 16/16** (`raw-out.log`, exit 0). No worker-realms
  listing flake this time — still two data points (M129 +
  M133); a third occurrence still triggers the M129
  follow-up look.
- **Gate 3: 23/23** (`gate3-out.log`, exit 0).
- **Probes: 11/11 both** (`probe-bidi.log`: 11 ×
  `firstFailure: null`; `probe-cdp.log`: 11 ×
  `"firstFailure":null`; both exit 0). **VM restart #40**
  hit mid-probe: the CDP probe had reached nextjs-org and
  the partial log shows a vuejs-org goto protocol error from
  the dying server — partial discarded, CDP + old probe
  re-run from scratch; the BiDi probe had already finished
  (11/11, DONE) and was kept.
- **Old probe: 2/3 as-run → 3/3 effective** (`probe-old.log`):
  example + Hacker News pass; Wikipedia goto PASSED
  (8,648 ms, innerText 109,530, textContent 146,806) but
  the screenshot step timed out at the 10 s cap (DEBUG
  binary under load — same flake class as the goto timeouts).
  Proof run (30 s cap + release binary): goto **8,964 ms**,
  screenshot ok (23,673 bytes), textContent **146,806**,
  innerText **109,530** → all three `firstFailure: null`.
  Proof script deleted after use.
- **jscompat: 73/0/2 both, exit 0** (`jscompat-bidi.log`,
  `jscompat-cdp.log`). Deferred remaining, in order:
  import maps (M136), cross-origin modules (M137).

## §7. Parent verification

- **Code read (own).** The binding is exactly the plan's shape:
  `init_import_meta` (`loader.rs:238`) binds `resolve` after
  the `url` set, closing over `base_url: Option<String>` (module
  path filtered by `parse_url`, else `document_url()` — the
  loader's own referrer rule, no new rule). The native fn calls
  `resolve_specifier` and nothing else — no inlined resolution,
  no origin check, no hidden property, no `HostState` capture.
  Errors throw `TypeError` via `JsNativeError::typ()` with the
  resolver's message verbatim. The `// SAFETY:` comment is
  present and the capture is exactly one `Option<String>`
  (plain data) — the third `from_closure` site in the crate
  (`loader.rs:297`); the `make_native` doc count is updated to
  "one of three" (`bindings.rs:416`). `FunctionObjectBuilder`
  `.name("resolve").length(1)`, set with the same `set(...,
  false, context)` shape as `url`.
- **Tests read (own).** The renamed test is honest
  strengthening: `hasResolve === 'function'`, exact resolves
  (relative, parent, root, cross-origin absolute), bare /
  `data:` / `javascript:` / empty all throw TypeError with the
  exact resolver messages. The no-URL test is a real case
  (`BoaRuntime::new_empty()` + `eval_module(…, "test")`),
  pinning `TypeError: import.meta.resolve: no base URL for
  this module` — no faking. `resolve_specifier` error-path
  unit tests already existed (`resolve_bare_and_bad_schemes_fail`),
  so no new unit tests were needed; the battery delta is
  exactly +1/phase (the no-URL test; the rename is net 0).
- **Plan correction owned (§5.1).** The plan (§0, §3.3, §6)
  predicted jscompat "stays 72 passed" by analogy with
  M132/M133. The analogy was wrong and the builder caught it:
  in M132/M133 the flipped entries were already PASSes
  asserting absence, so the count stayed 72; here the (B)
  entry was a bare `deferred(...)` line with no check at all,
  so converting it to a check adds one pass: **73/0/2**,
  total items 75 unchanged. Verified from the scripts
  (both drivers print `(B) import.meta.resolve` PASS). The
  engine behavior is right; my plan's arithmetic was wrong.
- **Builds (own):** debug exit 0 (26.82 s), release exit 0
  (2m 25 s).
- **Gates (own runs, fixed tree):** BiDi **8/8**, CDP **8/8**,
  exit 0.
- **Negative control (builder's logs, read in full):** BiDi
  **0/8**, CDP **0/8** — every check fails with `TypeError:
  "not a callable function"`. Checks 5/6/7 fail BECAUSE the
  throw is the wrong one: each asserts the error message
  carries the resolver's own wording ("no import maps" /
  "unsupported module scheme" / "empty module specifier"),
  and "not a callable function" contains none of it. The
  message guards are proven necessary — a naive "throws
  TypeError" assertion would have passed 5/6/7 vacuously.
- **Engine tests (own):** `module_import_meta_url_and_resolve`
  + `module_import_meta_resolve_without_base_url_throws`
  **2/2** first run.
- **Battery (own, `m135-logs-v/`):** **1602/1621+1 flake/
  1602/52 as-run → 1602/1622/1602/52 effective**, TND **73/47**
  (failed names byte-identical to M134), fuzz **2000/2000**
  (slowest 21,172 µs #0), M11 style ✓ + geometry ✓,
  cross-check **4951/47**. The one realtext failure is the
  known `m12_probe_layouts_stay_out_of_phases` flake —
  isolated re-run **1/1 PASS**, not a regression. Matches
  the builder's numbers effectively.
- **Regressions (own):** **162/162 CLEAN as-run**, exit 0 —
  third attempt: VM restart #41 killed attempt 1 at ~2 min
  (only playwright-c* logs written), VM restart #42 killed
  attempt 2 at ~14 min (117/162 reg logs, tally never
  written — partial discarded, never tallied). No failure
  in any attempt; both kills were restarts, not results.
- **Raw (own):** **16/16**, exit 0. No worker-realms listing
  flake — still two data points (M129 + M133).
- **Gate 3 (own):** **23/23**, exit 0.
- **Probes (own):** modern probe **11/11 both** (all
  `firstFailure: null`). Old probe **3/3 as-run** — Wikipedia
  goto **7,326 ms**, screenshot ok (23,673 bytes),
  textContent **146,806**, innerText **109,530**; the
  builder's screenshot flake did NOT recur in my run, so no
  proof run was needed.
- **jscompat (own):** **73/0/2 both**, exit 0. Deferred
  remaining: import maps (M136), cross-origin modules (M137).
- **Verdict:** M135 DONE. No gate correction, no test
  weakening, no plan premise overturned except the §5.1
  arithmetic, which the builder corrected on the record and
  I verified from the scripts. The M136 seam is real:
  `resolve` calls `resolve_specifier` and nothing else.

## §8. Logs

- `~/workspace/m135-logs/` (builder):
  - `gate-bidi-negctl.log` — BiDi gate 0/8 (unmodified tree).
  - `gate-cdp-negctl.log` — CDP gate 0/8 (unmodified tree).
  - `gate-bidi.log` — BiDi gate 8/8 (fixed tree).
  - `gate-cdp.log` — CDP gate 8/8 (fixed tree).
  - `battery-run.log`, `battery-default.log`,
    `battery-realtext.log`, `battery-nodefault.log`,
    `battery-stub.log`, `battery-true-nodefault.log`,
    `battery-m11-style.log`, `battery-m11-geometry.log`,
    `battery-progress.txt`, `fuzz.log` — battery attempt 1
    (full run, ~38 min on a loaded VM).
  - `regressions-out.log` + `reg-*.log` — regressions 162/162
    CLEAN as-run (both new gates 8/8 inside).
  - `raw-out.log` + `raw-*.log` — raw 16/16.
  - `gate3-out.log` + `gate3-*.log` — Gate 3 23/23.
  - `probe-bidi.log`, `probe-cdp.log` — probes 11/11 both
    (BiDi kept from the pre-restart run; CDP re-run after
    VM restart #40).
  - `probe-old.log` — old probe 2/3 as-run (Wikipedia
    screenshot flake).
  - `probe-old-wiki-proof.log` — old probe proof run 3/3
    (30 s cap + release binary).
  - `jscompat-bidi.log`, `jscompat-cdp.log` — jscompat 73/0/2
    both.
  - `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
    `run-gate3.sh` — suite drivers copied from
    `m134-logs-v/`, `L=` updated in all four (diff = only
    the `L=` line). No driver content changes: the new gates
    enter regressions via the existing `puppeteer-*.mjs` /
    `playwright-*.mjs` globs (160 → 162); raw stays 16 (no
    new named raw runs); Gate 3 stays 23 (fixed list, M135
    gates not in it).
- Final tallies (builder, own runs): builds debug + release
  exit 0, 3 pre-existing warnings (lib); engine tests 2/2
  (1 renamed + 1 new); gates BiDi **8/8** + CDP **8/8**
  (negctl **0/8 both**); battery **1602/1622/1602/52 CLEAN
  as-run**, TND 73/47, fuzz 2000/2000 (slowest 10,803 µs
  #0), M11 ✓✓, cross-check **4951/47**; regressions
  **162/162 CLEAN as-run**; raw **16/16**; Gate 3 **23/23**;
  probes **11/11 both**; old probe **2/3 as-run → 3/3
  effective** (Wikipedia screenshot flake proven: goto
  8,964 ms, screenshot 23,673 bytes, textContent 146,806,
  innerText 109,530); jscompat **73/0/2 both, exit 0**.
- **Parent verification tallies (own runs, see §7):** builds debug
  + release exit 0; engine tests 2/2; gates BiDi **8/8** + CDP
  **8/8** (negctl **0/8 both**, read in full); battery
  **1602/1622/1602/52 effective** (realtext 1 known m12 flake,
  isolated 1/1), TND 73/47, fuzz 2000/2000 (slowest 21,172 µs
  #0), M11 ✓✓, cross-check **4951/47**; regressions **162/162
  CLEAN as-run** (third attempt — VM restarts #41/#42 killed
  attempts 1–2); raw **16/16**; Gate 3 **23/23**; probes
  **11/11 both**; old probe **3/3 as-run** (Wikipedia goto
  7,326 ms, screenshot 23,673 bytes, textContent 146,806,
  innerText 109,530); jscompat **73/0/2 both, exit 0**.
- `~/workspace/m135-logs-v/` (parent): `gate-bidi.log`,
  `gate-cdp.log`, `battery-run.log` + phase logs,
  `battery-progress.txt`, `fuzz.log`, `regressions-out.log`,
  `raw-out.log`, `gate3-out.log`, `probe-bidi.log`,
  `probe-cdp.log`, `probe-old.log`, `jscompat-bidi.log`,
  `jscompat-cdp.log`, `run-battery.sh`, `run-regressions.sh`,
  `run-raw.sh`, `run-gate3.sh` (copied from `m135-logs/`,
  `L=` updated in all four, diff = only the `L=` line).
