# M135 — PLAN: `import.meta.resolve(specifier)`

## §0. Summary

Fourth of the six-DEFERRED chain (El 2026-11-23 17:44 "Gas semua"):
M132 classList ✓ → M133 firstElementChild ✓ → M134
navigator.userAgent/platform ✓ → **M135 import.meta.resolve** →
M136 import maps → M137 cross-origin modules. No choice opens
between milestones; the choice opens again only after M137.

`import.meta.url` exists since M10; `import.meta.resolve` does
not — Boa 0.22.0 provides no `resolve` on the import.meta
object, and Veyra deliberately leaves it absent
(`loader.rs:30-32`: "stays absent, never faked"). M135 binds
it: `import.meta.resolve(specifier)` returns the resolved
absolute URL string, using the resolution rules the loader
already implements (`resolve_specifier`, `loader.rs:74`).

Expected outcome: jscompat **72/0/2** both paths (the (B)
`import.meta.resolve` check flips from deferred to pass);
results-doc row 57 `import.meta.resolve` DEFERRED → PASS and
DEFERRED-list row 194 removed; no capability-matrix row change
(row 100 stays PARTIAL until M136 adds import maps — see §2.5).

## §1. Problem and evidence

- `crates/veyra-js/src/loader.rs:30-32` (module doc): "`import.meta.url`
  is set to the module's absolute URL (`init_import_meta`).
  `import.meta.resolve` is NOT provided by Boa 0.22 — it stays
  absent (spike: `typeof` is `'undefined'`), never faked."
- `crates/veyra-js/src/runtime.rs:5824`
  `module_import_meta_url_and_no_resolve` PINS the absence:
  `hasResolve = typeof import.meta.resolve` asserts
  `"undefined"`. This test must be updated (renamed, absence →
  presence + exact values), the M134 pattern — honest
  strengthening, never a weakening.
- `crates/veyra-bidi/tests/client/jscompat-bidi.mjs:274`:
  `deferred('(B) import.meta.resolve', 'not provided
  (loader.rs:31; matrix row 100 PARTIAL)')`. Same line in
  `jscompat-cdp.mjs`. The (B) section already probes
  `import.meta.url` via the fixture (`module-loading.html:12`
  sets `#meta` to `'meta-url:' + import.meta.url`).
- `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` row 57:
  `import.meta.resolve` DEFERRED; DEFERRED-list row 194.
  Headline + §J narrative stay the 2026-11-22 snapshot (the
  M132 §7.7 re-baseline follow-up is still open — do NOT
  re-baseline in this milestone).
- `docs/TEST_CAPABILITY_MATRIX.md` row 100: `import.meta`
  PARTIAL (url yes, resolve no).

## §2. Design

### §2.1 Binding point

Bind `resolve` on the import.meta object inside
`init_import_meta` (`loader.rs:238`), next to the existing
`url` set — same `import_meta.set(..., false, context)` shape.
One function per module, closing over that module's URL (the
same URL the `url` property was set from: `module.path()`,
falling back to the document URL per `referrer_url`,
`loader.rs:116` — the loader's own referrer rule, not a new
one). If the module has no URL at all (no path, no document
URL), `resolve` throws `TypeError` — there is nothing to
resolve against. Pin this in a test (see §3).

### §2.2 Semantics — WHATWG HTML Standard, `import.meta.resolve`

`import.meta.resolve(specifier)` returns the resolved URL as
a string. Resolution is **syntactic only**: it does NOT fetch,
and it does NOT enforce same-origin — a cross-origin absolute
URL resolves to its string fine; importing it still fails at
fetch time under the loader's same-origin policy (that failure
is M137's gate, not this milestone's). Do NOT add an
origin check to `resolve`.

Failure → throw **`TypeError`** (spec: unresolvable specifier
throws TypeError), carrying the existing `resolve_specifier`
error message verbatim (`"bare specifier not supported (no
import maps): …"`, `"unsupported module scheme: …"`,
`"empty module specifier"`). The resolution rules ARE
`resolve_specifier(referrer, specifier)` (`loader.rs:74`) —
relative (`./`, `../`), root-relative (`/`), absolute
`http(s)` URLs resolve; bare specifiers fail (no import maps
until M136); non-`http(s)` schemes fail; empty fails. No new
resolver: reuse the function the loader itself calls at
`loader.rs:207`.

### §2.3 Native-function construction — the GC-safety rule

The resolve function must capture the module URL, a plain
Rust `String`. Follow the `make_native` precedent
(`bindings.rs:401-429`): `NativeFunction::from_closure` is
`unsafe` because Boa's GC does not trace closure bodies — the
closure must capture **plain data only, never a GC-managed
value** (`JsValue`/`JsObject`/`JsString`). A `String` URL is
plain data, so a loader-local `from_closure` call capturing
only that `String` satisfies the invariant — but it MUST carry
a `// SAFETY:` comment in the `make_native` wording, and the
parent verifies the capture list. Do NOT stash the URL on the
import.meta object as a hidden property, and do NOT capture
`HostState` (the loader has no business with it). If Boa
0.22.0 offers a non-capturing constructor that fits, prefer it
and say so in the eval doc; the capture shape above is the
fallback, not a mandate.

### §2.4 `resolve` is a plain function, not a getter

`typeof import.meta.resolve === 'function'`. It takes exactly
one argument (extra arguments ignored, per WebIDL `any`
conventions — do not throw on arity); a non-string argument is
converted with `ToString` (Boa's argument conversion — a
`Symbol` argument throws `TypeError` from the conversion
itself, which is correct). The function is writable /
configurable per the ordinary `import.meta` object (Boa
default `set` — same as `url`); do NOT make it an accessor.

### §2.5 Seam for M136 (import maps) — structure, don't build

M136 will make bare specifiers resolve through import maps.
`resolve` MUST go through one function the map work can hook:
the binding calls `resolve_specifier` (or a thin wrapper
around it) — never inline the resolution logic in the native
fn. Do NOT implement any map lookup in M135; a bare specifier
still throws. Record the seam in the eval doc §5 so M136's
audit starts there.

### §2.6 Non-goals (all held)

Import maps (M136); cross-origin module FETCH (M137);
`import.meta.url` behavior (untouched); `import()` (untouched);
worker `import.meta` (worker scope has its own loader path —
out of scope unless the same `init_import_meta` already serves
it; if workers share it, they get `resolve` for free and the
eval doc says so — do NOT add worker-specific work).

## §3. Implementation

1. `loader.rs`: in `init_import_meta`, after the `url` set,
   build the `resolve` native fn closing over the module URL
   (§2.3) and `set` it on the object. The fn body: convert
   arg 0 to string → `resolve_specifier(&url, &spec)` →
   `Ok` → return the string; `Err(msg)` → throw `TypeError`
   with `msg` (use the crate's existing `throw_named` /
   error-throwing helper — check what `loader.rs` / `runtime.rs`
   already use for TypeError; do NOT invent a new error path).
   Update the module doc at `loader.rs:30-32` (resolve is now
   provided; bare specifiers still fail until M136).
2. Tests (`runtime.rs`, module harness):
   - Rename `module_import_meta_url_and_no_resolve` →
     `module_import_meta_url_and_resolve`; assert `url` exact,
     `typeof resolve === 'function'`, `resolve('./b.js')`
     exact, `resolve('/root.js')` exact, `resolve` of an
     absolute URL exact, bare specifier throws TypeError with
     the "no import maps" message, `data:` / `javascript:`
     scheme throws TypeError, empty string throws TypeError,
     cross-origin absolute URL resolves to its string
     (syntactic only — §2.2; do NOT assert the import works).
   - No-URL case: if the harness can produce a module with no
     path and no document URL, assert `resolve` throws
     TypeError; if it cannot, say so in the eval doc and do
     NOT fake the case.
   - `resolve_specifier` unit tests (`loader.rs` tests module):
     add the error-path cases if not already covered (bare,
     non-http scheme, empty). Count the new tests explicitly
     in the eval doc — battery delta must be named, not
     discovered (M134 pattern: exactly +6/phase).
3. Fixture + jscompat: `tests/jscompat-fixtures/module-loading.html`
   adds a resolve read (new element, e.g. `#resolve`, set to
   `import.meta.resolve('./sibling.js')` — pick a sibling name
   that needs no file to exist: resolution is syntactic, no
   fetch happens). Both `jscompat-bidi.mjs` and
   `jscompat-cdp.mjs`: replace the `:274` deferred line with a
   `check('(B) import.meta.resolve', …)` asserting the exact
   resolved absolute URL (prefix `http://127.0.0.1:` +
   `/module-loading.html` directory + `./sibling.js` resolved).
   Mirror M132/M133: the (B) check was a deferred, not a pass
   — jscompat stays 72 passed, deferred drops 3 → 2.
4. Results doc: row 57 → PASS (M135); DEFERRED-list row 194
   removed. Matrix row 100 stays PARTIAL (resolve yes, maps no
   — the M136 half is still open).

## §4. Gates

New gate scripts, one per driver (same shape as M132–M134):

- `crates/veyra-bidi/tests/client/puppeteer-import-meta-resolve-bidi.mjs`
- `crates/veyra-devtools/tests/client/playwright-import-meta-resolve.mjs`

8 checks each (suggested; the builder may merge/split with a
reason recorded in the eval doc, but the count must be stated
before the run):

1. `resolve('./x.js')` exact (relative, same dir).
2. `resolve('../up.js')` exact (parent traversal).
3. `resolve('/root.js')` exact (root-relative).
4. `resolve('https://example.com/abs.js')` exact (absolute,
   cross-origin — syntactic only, §2.2).
5. Bare specifier (`'lodash'`) throws TypeError.
6. Non-http scheme (`'data:text/javascript,…'`) throws TypeError.
7. Empty string throws TypeError.
8. `typeof import.meta.resolve === 'function'` AND
   `import.meta.url` unchanged by the milestone (regression
   guard — the (B) url check already covers it in jscompat,
   but the gate pins the pair together).

Negative control (REQUIRED, run live on the unmodified tree):
**0/8 both**, first run, no gate correction. Watch for vacuous
passes (M132 lesson): checks 5/6/7 must fail on the old tree
because `resolve` is `undefined` (calling it throws
TypeError — which would PASS a naive "throws TypeError"
assertion!). Guard them: assert the throw comes from calling
a function that EXISTS — e.g. check `typeof resolve ===
'function'` first inside the same check, or assert the error
message contains "no import maps" / the scheme message (the
old tree's TypeError is "not a function" / "undefined is not
a function"). If any check passes on the old tree, the gate
is corrected BEFORE the fixed-tree run, and the correction is
recorded (M112 precedent — the gate was wrong, not the engine).

## §5. Deviations / follow-ups (open, recorded here)

- Worker `import.meta.resolve`: whichever the loader sharing
  gives (see §2.6) — record the observed behavior, do not
  extend scope.
- M136 seam (§2.5): `resolve` must consult import maps once
  they exist.
- The M132 §7.7 results-doc headline re-baseline is still open;
  NOT this milestone.

## §6. Verification (parent, after build)

Own runs: builds debug + release; gates 8/8 both + negctl
0/8 both (read in full); engine tests (new count named in §3);
battery (delta = the new test count, named); regressions
(+2 via the globs — 160 → 162); raw 16/16; Gate 3 23/23;
probes 11/11 both; old probe 3/3 (Wikipedia flake → proof
run if it appears); jscompat **72/0/2 both**. Logs in
`~/workspace/m135-logs/` (builder) and `~/workspace/m135-logs-v/`
(parent); drivers copied from `m134-logs-v/`, `L=` updated in
ALL FOUR drivers FIRST, then diffed.
