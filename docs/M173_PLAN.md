# M173 — Import-map `"scopes"` + worker import maps (chain item 17)

Chain item 17 (El 2026-12-07 19:32 WIB: "Gas item 17 dulu (import-map scopes)").
Parent audit: 2026-12-07 ~19:35 WIB (repo + live HTML Standard text).
Builder logs: `~/workspace/m173-logs/`. Parent logs: `~/workspace/m173-logs-v/`.

## §1 Goal and scope

M173 closes the M136 Tier 2 line: the `"scopes"` member of an import
map is parsed and honored for documents (Window). It also settles
the second half of the item name — **worker import maps** — by
evidence, not by building it (see §1.3).

### §1.1 IN (part A: scopes, documents)

- Parse `"scopes"`: a map from scope-prefix URL to a module
  specifier map. Scope keys are URLs, resolved against the map's
  base URL (the document URL for inline maps) AT PARSE TIME, like
  mapped values. An invalid scope key (unresolvable URL) skips
  that whole scope entry; a non-object scope value skips that
  scope entry. Per-entry validation, never fail the whole map.
- A map with ONLY `"scopes"` and no `"imports"` is now VALID
  (spec: both members are optional). This REVERSES the M136
  assert at `import_map.rs:340` — update that test, do not delete
  it silently: the test's comment must say the spec changed the
  answer (scopes-only is a usable map now).
- Referrer-aware lookup: `ImportMap::lookup` gains the referrer
  (the importing module's serialized base URL). Scope selection
  per spec step 10: the most-specific scope whose prefix equals
  the referrer URL, or ends with `/` and is a code-unit prefix
  of it, wins; scopes are tried most- to least-specific, then
  top-level `"imports"`. Within one scope map the M136 rules
  hold (exact beats prefix, longest prefix wins, `null` blocks).
- A `null` entry that MATCHES in a scope throws immediately
  (`TypeError`, "blocked by import map") — NO fallback to a
  less-specific scope or to top-level `"imports"` (spec: the
  throw terminates the whole resolve). A `null` entry that does
  NOT match (different scope, shorter prefix) does not block.
- `import.meta.resolve` respects scopes through the same seam
  (it calls `resolve_specifier` with the referrer).
- Engine tests in `import_map.rs` (parse + lookup with
  referrers) and `loader.rs` / `runtime.rs` (scoped module
  graphs, `import.meta.resolve` with a scope).

### §1.2 IN (part B: the worker pin — a negative control, not a feature)

- Gate-pins the spec outcome in a dedicated worker: a bare
  specifier throws `TypeError` EVEN WHEN the creating document
  has an import map (the document's map is NOT inherited);
  URL-like imports in workers still resolve normally. Worker
  runtimes keep `import_map: None` (M136 §5.5, unchanged).
- Engine test pins `import_map: None` for a worker runtime.

### §1.3 The worker-import-maps finding (parent audit, live spec)

The live HTML Standard §8.1.5.1 step 5, read 2026-12-07 from
`html.spec.whatwg.org/multipage/webappapis.html`:

> "Let *importMap* be an empty import map. If *settingsObject*'s
> global object implements `Window`, then set *importMap* to
> *settingsObject*'s global object's import map."

A worker's global object is a `DedicatedWorkerGlobalScope`, not
a `Window` — so in a worker the import map is EMPTY by spec.
There is no worker import map in the current HTML Standard (MDN
says the same: import maps "do not apply to ... modules loaded
into workers or worklets"). Building one would be a Veyra
extension that CONTRADICTS the spec's deliberate Window-only
gate — so M173 does NOT build it. The worker half of the item
name is closed as a deliberate spec non-gap, pinned by the
part-B gate checks. If El wants a Veyra extension anyway, that
is a separate decision, not this milestone.

### §1.4 OUT

- Multiple import maps merging (M136: first valid map wins;
  second/late/external maps ignored + recorded — unchanged).
- URL-like keys inside maps (M136 limitation, unchanged).
- URL-like specifier remapping (the `resolve_specifier` bypass
  for `./`, `../`, `/`, absolute URLs is unchanged — scopes
  select among maps only for the bare-specifier path; a
  URL-like specifier never consults any map).
- The `"integrity"` member (SRI for modules; Veyra does no
  module SRI — record, don't build).
- Shared/service workers, worklets.
- Worker import maps (spec non-gap, §1.3).

## §2 Live HTML Standard text (parent's read, 2026-12-07)

`html.spec.whatwg.org/multipage/webappapis.html` §8.1.5.1
(resolution algorithm) + §8.1.5.2 (import maps), crawled
2026-12-07 12:33 UTC.

- Step 4–5: import map starts empty; set from the global
  object's import map ONLY when the global implements `Window`.
- Step 10: "For each *scopePrefix* → *scopeImports* of
  *importMap*'s scopes: If *scopePrefix* is *serializedBaseURL*,
  or if *scopePrefix* ends with U+002F (/) and *scopePrefix* is
  a code unit prefix of *serializedBaseURL*: resolve an imports
  match in that scope; first non-null result wins (break)."
- Step 11: if no scope matched, resolve against
  *importMap*'s imports. Step 12: if still null, result is
  *asURL* (URL-like resolution). Step 14: else throw `TypeError`
  (bare specifier not remapped).
- "Resolve an imports match": exact key wins; a `null`
  resolutionResult throws immediately (terminates the whole
  algorithm, no fallback); prefix keys (trailing `/`) match
  when the key is a code-unit prefix of the normalized
  specifier AND either *asURL* is null or *asURL* is special;
  the mapped URL is parsed with the after-prefix portion, and
  a result that backtracks above its prefix throws.
- §8.1.5.2: scopes are consulted most- to least-specific
  ("specificity is measured by sorting the scopes using the
  code unit less than operation" — `/scope2/scope3/` beats
  `/scope2/` beats top-level imports). The spec's example
  table: referrer `/scope1/r.mjs` → all top-level;
  `/scope2/r.mjs` → `a` from the scope, `b`/`c` top-level;
  `/scope2/scope3/r.mjs` → `a` from `/scope2/`, `b` from
  `/scope2/scope3/`, `c` top-level.
- Parse: both `"imports"` and `"scopes"` are optional members
  of the JSON object; scope values are module specifier maps.

Veyra deltas vs the spec (recorded, not fixed here): Veyra
has no URL-like keys and no URL-like remapping (M136); Veyra
has no "resolved module set" / merge rules (multiple maps are
OUT); the spec's prefix rule requires *asURL* null-or-special
(Veyra's bare-only path always has *asURL* null — the
condition is vacuous for the scoped bare path, so no
behavioral gap for M173's scope).

## §3 Verification targets

- Gate `puppeteer-import-map-scopes-bidi.mjs`: **18 checks**,
  both drivers (fixture HTTP server in-script, `page.workers()`
  for the worker checks, poll up to 5 s). Negctl target **0/18**
  vs the M172 binary (`~/workspace/m172-logs-v/veyra-debug-m172`,
  sha verified `dbcb55dc…`).
- Gates-prev: M153 44/44, M163 13/13, M164 raw 12 + Puppeteer 2,
  M165 10/10, M166 14/14, M167 14/14, M168 17/17, M169 17/17,
  M170 28/28, M171 18/18, M172 18/18, cors-fetch 32/32, M120
  worker gates (BiDi 5/5, CDP 3/3, raw as reported).
- Battery: default/realtext/nodefault +N engine tests, stub
  75/0, TND 104/47 identical set, fuzz 2000/2000, m11 exit 0.
- Regressions 239 + new gate scripts; raw 17/17; Gate 3 23/23;
  jscompat 80/0/0 + 80/0/0 + 6/6 (the (B) import-maps check
  stays passing); lib veyra-js 342+N / workspace 985/0
  effective; matrix 197+N rows / VERIFIED 87+1 (the import-maps
  row notes scopes; M173 row added to BOTH files); CDP 92/16;
  probes modern 34/36 both, old 3/3.

## §4 Gate design (18 checks)

Fixture: two app dirs on the in-script HTTP server,
`/scope2/` and `/scope2/scope3/` (+ `/scope1/`), each with a
referrer module that imports the same bare specifiers; a
top-level `"imports"` map + a `"scopes"` map in the document's
`<script type="importmap">`. Each check evaluates in the page
(or worker) and returns a named pass/fail; every evaluate is
total (try/catch → named failure).

1. Scope applies: referrer under `/scope2/` resolves `a` to
   the scoped URL (not the top-level one).
2. Most-specific scope wins: referrer under `/scope2/scope3/`
   resolves `b` to the deeper scope's URL.
3. Fallback to top-level: referrer under `/scope2/scope3/`
   resolves `c` (absent from both scopes) to the top-level URL.
4. Non-matching referrer: referrer under `/scope1/` resolves
   `a` to the top-level URL.
5. Exact scope prefix: referrer URL exactly equal to a scope
   prefix (no trailing `/` on the referrer) matches the scope.
6. Scope null blocks: referrer under a scope whose map has
   `"x": null` throws `TypeError` on `x`.
7. Scope null does NOT fall back: check 6's specifier is NOT
   resolved from top-level `"imports"` (which has `x` mapped).
8. Shorter null loses: a `null` in a less-specific scope does
   not block when a more-specific scope maps the specifier.
9. Scopes-only map is valid: a document whose map has only
   `"scopes"` resolves scoped specifiers (and its top-level
   lookups fail as unmapped).
10. Invalid scope key skipped: a scope whose key is not a
    resolvable URL is ignored (its specifiers fall through to
    top-level).
11. Non-object scope value skipped: a scope whose value is not
    an object is ignored (fall through to top-level).
12. Prefix keys inside a scope: `lib/` inside a scope maps
    `lib/sub.js` with longest-prefix rules.
13. `import.meta.resolve` respects scopes: resolves `a` from a
    `/scope2/` module to the scoped URL.
14. `import.meta.resolve` null-in-scope throws `TypeError`
    (same as check 6, via the resolve seam).
15. Scope does not leak across documents: a second document
    with no import map fails the bare specifier (first-valid-map
    rule unchanged — no cross-document scope).
16. Worker bare specifier throws: in a dedicated worker,
    `import('my-lib')` rejects with `TypeError` EVEN THOUGH
    the creating document has an import map mapping it.
17. Worker URL-like import still resolves: a worker
    `import('./lib.js')` (relative URL) loads normally.
18. M120 boundary intact: window/document/fetch absent in the
    worker, `navigator` present (M172 re-pin).

Negctl: the same 18 checks run against the M172 binary must
all fail (0/18), exit 1 — scopes unparsed there (the
scopes-only map fails the whole parse, so checks 1–15 fail;
checks 16–18: 16 passes vacuously? NO — check 16's worker
throw must be observed as a throw on the M172 binary too,
since the worker has no map there either; the negctl counts
it as a pass-on-old-binary ONLY if the throw is observed for
the WRONG reason — the gate must distinguish: on the M172
binary check 16 must FAIL because the worker's `import()`
of a bare specifier fails with the no-map message, not the
scoped TypeError...). ADJUDICATION (parent, before the gate
is written): checks 16 and 17 are NOT negctl-discriminating —
the M172 binary already throws for bare specifiers in workers
(no map) and resolves URL-like imports. The negctl target is
therefore **0/16 discriminating checks** with checks 16–17
recorded as non-discriminating (they pass on both binaries
for the same reason) — the gate must report them separately
(`nondiscriminating: [16, 17]`) and the tally must show
`passed: 0` over the 16 discriminating checks. The builder
MUST NOT force 16/17 to fail on the old binary by asserting
a message that is wrong on the new one.

## §5 Expected deviations

- D1: scopes apply to bare specifiers only (URL-like
  remapping stays out — a `./x.js` specifier never consults
  any scope map, matching M136's bypass).
- D2: scope-prefix matching is by string prefix of the
  serialized referrer URL (no URL canonicalization beyond
  `VeyraUrl::to_display`, same as M136's parse-time
  resolution).
- D3: no "resolved module set" — a specifier resolved before
  a (first-valid) map is registered keeps its resolution
  (first-valid-map rule unchanged; multiple maps are OUT).

## §6 Follow-ups (not this milestone)

- Multiple import maps merging (spec §8.1.5.2 merge rules).
- URL-like keys in maps + URL-like specifier remapping.
- `"integrity"` member (module SRI).
- A Veyra-extension worker import map (only if El orders it
  — the spec says no; §1.3).
- The M135 §5.4 0-arg `import.meta.resolve()` WebIDL arity
  message (still open).
- The M132 §7.7 results-doc headline re-baseline (still open).
