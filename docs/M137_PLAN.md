# M137 — PLAN: cross-origin modules (remove the loader's same-origin gate)

## §0. Summary

Sixth and LAST of the six-DEFERRED chain (El 2026-11-23 17:44
"Gas semua"): M132 classList ✓ → M133 firstElementChild ✓ →
M134 navigator.userAgent/platform ✓ → M135 import.meta.resolve
✓ → M136 import maps ✓ → **M137 cross-origin modules**. No
choice opens between milestones; the choice opens again only
after M137 — which is when the whole six-DEFERRED chain closes.

The module loader is same-origin-only today — a POLICY decision,
not just code. M135 proved `import.meta.resolve` of a
cross-origin URL works syntactically while the FETCH still
fails; that fetch failure is this milestone's gate. Expected
outcome: jscompat **75/0/0 both paths** (the (B)
cross-origin-modules check flips from a bare deferred to a
pass — the M135 §5.1 arithmetic: 74 + 1 = 75, total items 75
unchanged); the DEFERRED list EMPTIES — zero deferred, zero
fails, for the first time; results-doc row 59 DEFERRED → PASS
and its DEFERRED-list entry (row 194) removed; matrix row 98
note corrected.

## §1. Problem and evidence

- `crates/veyra-js/src/loader.rs:240-246`
  (`load_imported_module`): AFTER `resolve_specifier`
  succeeds, a cross-origin absolute URL is rejected with
  `TypeError: cross-origin module import not supported:
  {abs}`. This is the ONLY cross-origin block for modules
  found in the M136 parent audit — the engine's module
  fetch hook (`engine-api/lib.rs:1704`, `set_module_fetch_
  hook`) shows no same-origin check at its site. The
  builder MUST audit the fetch path below the hook before
  assuming the loader check is the only gate: confirm no
  origin enforcement lives in the engine's resource fetch
  (`collect_resources` / batch 1, `lib.rs:6470+`) or in
  `veyra-net`.
- `crates/veyra-bidi/tests/client/jscompat-bidi.mjs:280`
  (and `:283` in `jscompat-cdp.mjs`):
  `deferred('(B) cross-origin modules', 'same-origin only
  by loader policy (matrix row 98)')`.
- `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` row 59:
  "Cross-origin modules | no (same-origin only) | ○ | ○ |
  DEFERRED"; row 194 (DEFERRED list). Row 114: "fetch
  cross-origin rejects (same-origin-only policy) | PASS" —
  this MUST stay PASS (see §2.3).
- `docs/TEST_CAPABILITY_MATRIX.md` row 98 (ES modules):
  "Same-origin only; no import maps, no `import.meta.
  resolve`, no cross-origin modules" — the first two are
  already stale (M135/M136); M137 fixes the third.
- No CORS implementation exists anywhere in the repo
  (grep finds nothing in `loader.rs` / `veyra-net`). The
  2026-11-11 audit lists CORS as a known limitation.
- `same_origin` (`loader.rs:61`) compares scheme + host +
  effective port — a different port on 127.0.0.1 IS
  cross-origin by this rule (the jscompat harness already
  uses this: its WS echo server runs on a different port
  "by design", `jscompat-bidi.mjs:50`).

## §2. Design

### §2.1 What ships — remove the gate, keep everything else

- **Delete the `same_origin` rejection in
  `load_imported_module`** (`loader.rs:240-246`). The
  resolved absolute URL goes to the fetch hook exactly as
  a same-origin URL does. The parsed-module cache
  (`self.parsed`, keyed by absolute URL) already dedupes
  cross-origin modules correctly — no cache change.
- **No new error type.** A cross-origin fetch that fails
  (DNS, connect, 404, bad MIME) fails through the EXISTING
  fetch-error path with the existing messages. The
  "cross-origin module import not supported" message is
  DELETED, not kept — the M135/M136 gates never pinned
  it (they pinned the resolver messages, not the loader
  gate), but the builder must grep for it and confirm no
  gate or test asserts it before deleting.
- **Entry modules included.** A cross-origin
  `<script type="module" src="https://other.com/x.js">`
  must load too — audit the external-script fetch path
  (`collect_resources` → batch 1 → `script_sources`) for
  origin enforcement. If that path has its own gate, it
  goes in the same milestone (same defect class, same
  fix); if it has none, the gate's entry-module check
  proves it. The gate MUST include a cross-origin entry
  module check (§4) — importing from inside a module is
  only half the surface.
- **`import.meta.resolve` needs no change** (it already
  resolves cross-origin URLs — M135 proved it). Import
  maps + cross-origin compose for free: a map entry may
  point at a cross-origin URL, and the import then loads.
  Gate check 6 pins the composition (§4).

### §2.2 CORS — explicitly NOT this milestone (documented deviation)

Per WHATWG HTML, module scripts are fetched with CORS mode
(the response needs `Access-Control-Allow-Origin`). Veyra
has NO CORS implementation, and building one is a separate,
bigger milestone (response-header parsing, preflight,
credentials mode — none of which exist). M137 Tier 1 loads
cross-origin modules WITHOUT CORS checks: any `http(s)`
URL the hook can fetch, loads. This is a deliberate,
recorded deviation in the same class as M81's sync-XHR
throw and M83's exclusions — NOT a hidden gap. The gate
must NOT assert any CORS behavior (no
`Access-Control-Allow-Origin` requirement, no preflight).
Record the deviation in the eval doc §5 with the exact
sentence above; the results-doc row notes it.

### §2.3 What M137 must NOT touch

- **`fetch()` / XHR stay same-origin-only.** The JS
  `fetch()` cross-origin rejection (`bindings.rs:5017,5509`)
  and the jscompat (F) check (row 114, PASS) are a
  SEPARATE policy and must keep passing. M137 touches
  module loading only. If the builder finds the module
  fetch hook shares code with the `fetch()` path, the
  change must be scoped to the module path — say how in
  the eval doc.
- **No change to `resolve_specifier`, import maps, or
  `import.meta.resolve`.** The resolver already resolves
  cross-origin URLs; the map already accepts cross-origin
  values (M136 parse: absolute `http(s)` values used
  as-is).
- **No change to the parsed-module cache, module identity
  (M118), or per-realm isolation (M111/M118).** A
  cross-origin module parsed in one realm stays that
  realm's module.

### §2.4 Non-goals (all held)

CORS (see §2.2 — separate milestone); `fetch()`/XHR
cross-origin (separate policy, stays rejected); opaque
vs CORS-mode distinctions; `crossorigin` attribute on
`<script>` (no attribute handling — the load works
regardless); worker cross-origin modules (workers share
the loader — if they get it for free, record it like
M135 §5.3 / M136 §5.5; no worker-specific work).

## §3. Implementation

1. **Audit first:** read `load_imported_module`
   (`loader.rs:227+`) end to end; grep the engine's
   module-hook fetch path and `collect_resources`/batch 1
   for origin enforcement; grep the whole repo for
   "cross-origin module import not supported" and for any
   test/gate pinning it. State the audit result in the
   eval doc §1 (which paths enforce origin, if any).
2. **Remove the gate** in `load_imported_module` (and any
   second gate the audit finds, same milestone). Keep
   `same_origin` itself — it is still used elsewhere
   (do NOT delete a helper other code needs; grep its
   callers first).
3. **Engine tests:** cross-origin import loads + export
   reads back (module hook stubbed to serve a second
   origin — the runtime test harness already stubs the
   hook, `runtime.rs:5683`); cross-origin import of a
   module that itself imports cross-origin (transitive);
   cross-origin import that 404s fails through the
   existing fetch-error path (message is the fetch error,
   NOT the deleted message); `fetch()` cross-origin still
   rejected (assert the boundary in a runtime test, not
   only in jscompat); import-map entry pointing
   cross-origin loads. Count new tests explicitly —
   battery delta must be named, not discovered.
4. **Fixture + jscompat:** the harness serves fixtures
   from ONE local HTTP server on a random port
   (`jscompat-bidi.mjs:35-48`, `furl(name)`). Add a
   SECOND server on another random port serving the same
   fixture dir (same pattern) — a different port IS a
   different origin per `same_origin`. New fixture
   `cross-origin-lib.mjs` (`export const v =
   'x-origin-ok'`) served from the second server; a
   module script on the first origin imports it via
   dynamic `import()` (static import of a cross-origin URL
   in the fixture page is fine too — the M136 gate lesson
   about static imports applies to per-check probing, not
   to the fixture). Both `jscompat-bidi.mjs` and
   `jscompat-cdp.mjs`: replace the cross-origin-modules
   deferred line with a `check('(B) cross-origin modules',
   …)` asserting the imported value. jscompat 74 → **75**
   passed, deferred 1 → **0**.
5. **Docs:** results-doc row 59 → PASS (M137) + note the
   no-CORS deviation, DEFERRED-list row 194 removed;
   matrix row 98 note corrected (cross-origin modules
   since M137). Headline + §J narrative stay the
   2026-11-22 snapshot (M132 §7.7 re-baseline still open).

## §4. Gates

New gate scripts, one per driver (same shape as M132–M136):

- `crates/veyra-bidi/tests/client/puppeteer-cross-origin-modules-bidi.mjs`
- `crates/veyra-devtools/tests/client/playwright-cross-origin-modules.mjs`

Each gate runs its own pair of loopback `http` servers
(main origin + second origin, different ports — the
M136 gate shape). 8 checks each (suggested; the builder
may merge/split with a reason recorded in the eval doc,
but the count must be stated before the run). Each probe
is a separate inline module using dynamic `import()` in
try/catch (the M136 shape — a failed STATIC import fails
the link phase before any code runs):

1. Cross-origin static import loads, export reads back
   (via dynamic `import()` of a cross-origin URL — the
   per-check probe; the static-import shape is covered
   by check 7's entry module).
2. Cross-origin import of a module that itself imports
   cross-origin (transitive).
3. `import.meta.resolve('https://other-origin/x.js')`
   returns the URL AND the resolved module loads (M135
   seam + M137 fetch, together).
4. Cross-origin import that 404s throws (fetch error,
   NOT the deleted "not supported" message — assert the
   message does NOT contain "not supported").
5. `fetch()` cross-origin still rejects (the boundary —
   modules yes, `fetch()` no; assert the rejection).
6. Import-map entry pointing cross-origin loads (M136 +
   M137 composition).
7. Cross-origin ENTRY module (`<script type="module"
   src>` from the second origin) loads and its export is
   visible.
8. Same-origin import still loads (no regression in the
   common case — the control check).

Negative control (REQUIRED, run live on the unmodified
tree): **0/8 both**, first run, no gate correction. On the
old tree every cross-origin import throws `TypeError:
"cross-origin module import not supported: …"` — checks
1–3, 6–7 fail on the missing value, check 4 fails on the
message (it asserts the error does NOT contain "not
supported"), check 5 passes on the old tree BY DESIGN
(the `fetch()` boundary is unchanged behavior — a check
that passes on the old tree must be flagged in the eval
doc as a control, not a gate; if it bothers the count,
move it to an engine test and replace it with a second
same-origin control — the builder decides BEFORE the
fixed-tree run and records the decision). If any other
check passes on the old tree, the gate is corrected
BEFORE the fixed-tree run and the correction is recorded
(M112 precedent).

## §5. Deviations / follow-ups (open, recorded here)

- **No CORS for module fetches** (§2.2) — deliberate,
  recorded deviation; real CORS is a separate milestone.
- The M132 §7.7 results-doc headline re-baseline is still
  open; NOT this milestone. The M135 §5.4 0-arg
  `resolve()` WebIDL arity message is still open; NOT
  this milestone. The M136 §7 parent-found deviation
  (`null`-valued prefix keys do not block) is still open;
  NOT this milestone (do not bundle it in).

## §6. Verification (parent, after build)

Own runs: builds debug + release; gates 8/8 both + negctl
0/8 both (read in full); engine tests (new count named in
§3); battery (delta = the new test count, named);
regressions (+2 via the globs — 164 → 166); raw 16/16;
Gate 3 23/23; probes 11/11 both; old probe 3/3 (Wikipedia
flake → proof run if it appears); jscompat **75/0/0 both**.
Logs in `~/workspace/m137-logs/` (builder) and
`~/workspace/m137-logs-v/` (parent); drivers copied from
`m136-logs-v/`, `L=` updated in ALL FOUR drivers FIRST,
then diffed. When M137 is DONE and verified, the chain
closes — the parent reports the CHAIN as done to El and
the choice opens again.
