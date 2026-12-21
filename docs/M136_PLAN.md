# M136 — PLAN: import maps (`<script type="importmap">`, Tier 1: `imports`)

## §0. Summary

Fifth of the six-DEFERRED chain (El 2026-11-23 17:44 "Gas semua"):
M132 classList ✓ → M133 firstElementChild ✓ → M134
navigator.userAgent/platform ✓ → M135 import.meta.resolve ✓ →
**M136 import maps** → M137 cross-origin modules. No choice
opens between milestones; the choice opens again only after M137.

No import map support exists anywhere in Veyra today
(`loader.rs:17`: "no import maps in M10"; `loader.rs:35`:
"import maps arrive (M136)"). M136 adds Tier 1 import maps
per the WHATWG HTML Standard / WICG import-maps spec:
an inline `<script type="importmap">` JSON document with a
top-level `"imports"` mapping, consulted by the module
resolver — so bare specifiers (`import 'lodash'`,
`import.meta.resolve('lodash')`) resolve through the map
instead of failing. `"scopes"` is Tier 2 — explicitly NOT
this milestone.

Expected outcome: jscompat **74/0/1** both paths (the (B)
`import maps` check flips from a bare deferred to a pass —
the M135 §5.1 arithmetic applies: 73 + 1 = 74, total items
75 unchanged); results-doc import-maps row DEFERRED → PASS
and its DEFERRED-list entry removed; matrix rows 98 + 100
notes corrected (both still say `import.meta.resolve` is
absent — stale since M135; M136 fixes them because it touches
the module rows anyway, per M135 §5.2).

## §1. Problem and evidence

- `crates/veyra-js/src/loader.rs:17,35,75,101`: bare
  specifiers fail with `"bare specifier not supported (no
  import maps): {specifier}"`; the doc names M136 as the
  arrival point; `loader.rs:262` is the M135 seam comment
  ("import maps hook into `resolve_specifier`").
- `crates/veyra-bidi/tests/client/jscompat-bidi.mjs:277`
  (and `:280` in `jscompat-cdp.mjs`):
  `deferred('(B) import maps', 'no loader support (matrix
  row 103 NOT_IMPLEMENTED)')`. Check what matrix row 103
  actually is before citing it — the M135 audit found only
  rows 98 (ES modules) and 100 (`import.meta.url`) mentioning
  modules; the plan's row-103 cite may be stale.
- `crates/veyra-resource/src/scan.rs:519,651`: the resource
  scanner already treats `<script type="importmap" src>`
  as NOT a fetchable resource (the test asserts `i.js` is
  NOT in the URL list). Correct per spec: external import
  maps are not supported — maps are inline only.
- No `importmap` handling exists in the DOM, parser, engine,
  or loader (grep finds nothing outside `scan.rs` + the
  loader's "no import maps" strings).
- `serde_json = "1"` is already a dependency of `veyra-js`
  (`Cargo.toml:17`) — the map JSON parser needs no new dep.
- `VeyraModuleLoader` (`loader.rs:150`) holds
  `Rc<RefCell<HostState>>` + the parsed-module cache;
  `document_url()` reads `HostState.shared.document_url`
  (`loader.rs:193`). The map's home should follow that
  shape — per-realm, per-document, never shared across
  contexts/tabs (M118: each runtime builds its OWN loader).

## §2. Design

### §2.1 What ships (Tier 1) — WHATWG HTML Standard import maps

- **Inline only.** `<script type="importmap">` with inline
  JSON. A `src` attribute is ignored (never fetched — the
  scanner already guarantees this; the engine must not fetch
  it either).
- **Top-level `"imports"` only.** A JSON object mapping
  specifier keys to string values (or `null`, §2.3). Keys are
  bare specifiers or bare-specifier prefixes ending in `/`.
  `"scopes"` is NOT parsed in this milestone — if present it
  is ignored (record the deviation in the eval doc; M136's
  gate must not assert scope behavior either way).
- **Exact keys** map one bare specifier to one URL string.
- **Prefix keys** (ending in `/`) map a bare-specifier
  prefix: longest matching prefix wins; the remainder is
  appended to the mapped value. The mapped value for a
  prefix key MUST end in `/` — otherwise that entry is
  invalid and ignored (spec; record + ignore, do not throw
  the whole map away for one bad entry — see §2.4).
- **Mapped values resolve against the document base URL**
  (the import map's base URL for inline maps): a relative
  mapped value (`"./vendor/lodash.js"`) resolves against
  the document URL; an absolute `http(s)` value is used
  as-is. Non-`http(s)` mapped values are invalid entries
  and ignored (same rule as the loader's scheme gate).
- **Only bare specifiers consult the map.** Relative
  (`./`, `../`), root-relative (`/`), and absolute-URL
  specifiers bypass the map entirely (spec: the map only
  remaps bare specifiers). `import.meta.resolve` consults
  the map for free — it calls `resolve_specifier` (§2.5).

### §2.2 Where the map lives, and when it registers

- **Home:** the map lives with the loader's per-realm state
  — the same place `document_url` lives (`HostState.shared`,
  read via `loader.rs:193`) or in the loader itself. The
  builder chooses, with one hard constraint: the map MUST
  be per-realm / per-document. Two tabs, two contexts, and
  two navigations must never see each other's maps (M118
  isolation; M42 context scoping). A navigation clears the
  map (new document, new map). Say where it lives in the
  eval doc.
- **Registration point:** `collect_scripts` /
  `collect_scripts_with_sources` (`executor.rs:129,199`)
  classify script elements into `ScriptEntry`s (`ScriptKind`
  is Classic/Module only, `executor.rs:40`). Importmap
  script elements must be collected in document order and
  registered BEFORE any module entry executes — the map is
  registered at collection time, not at run time. The
  engine's `run_scripts` (`engine-api/lib.rs:2475`) runs
  entries after collection, so a map registered during
  collection is in place for every module load in that run.
- **One map per document (spec).** The FIRST valid
  `<script type="importmap">` in document order wins. A
  second importmap script is ignored + an error is recorded
  through the existing script-error channel used by
  `run_scripts` errors — if no such channel fits cleanly,
  ignore silently and record the deviation in the eval doc
  (do NOT invent a new error plumbing system for this).
- **A map after a module load is ignored (spec).** If a
  module entry has already executed in this document run
  before an importmap script is reached, that map is ignored
  + an error recorded as above. In Veyra's collect-then-run
  shape this means: registration happens during collection,
  and any importmap element AFTER the first module element
  in document order is ignored. The gate pins this (§4).

### §2.3 `null` values block (spec, cheap, include it)

A mapping to JSON `null` means the specifier is BLOCKED:
resolving it throws `TypeError` (same error shape as the
other resolver failures). One-line behavior — include it in
Tier 1, with a gate check.

### §2.4 Invalid maps fail closed, per entry

- Invalid JSON → the whole map is ignored + error recorded
  (§2.2 channel); module resolution proceeds as if no map
  existed (bare specifiers fail with the existing message).
- `"imports"` missing or not an object → same (map ignored).
- A non-string, non-null value → that ENTRY is ignored, the
  rest of the map still applies.
- A prefix key whose value does not end in `/` → that ENTRY
  is ignored.
- A mapped value with a non-`http(s)` scheme → that ENTRY is
  ignored.
- Never throw from map processing into the page run: a bad
  map is an error record + ignore, never a page-script throw.

### §2.5 The resolution hook — the M135 seam, used as designed

Bare-specifier resolution goes through `resolve_specifier`
(`loader.rs:74`) and NOTHING else. The map consult happens
inside `resolve_specifier` (or a thin wrapper the binding
and the loader both call — the M135 native fn calls
`resolve_specifier`, so `import.meta.resolve` gets maps for
free). Order inside the function for a bare specifier:
1. map lookup (exact key, else longest prefix);
2. mapped → resolve the mapped value against the document
   base URL and return it (still syntactic — no fetch, no
   origin check at resolve time; the fetch-time same-origin
   policy is untouched, M137's scope);
3. mapped `null` → TypeError (blocked);
4. unmapped → TypeError. **Message rule (M135 gates must
   keep passing untouched):** when NO map is registered,
   keep the existing message verbatim (`"bare specifier not
   supported (no import maps): {specifier}"`); when a map IS
   registered but the specifier is unmapped, use
   `"bare specifier not in import map: {specifier}"`.
   The M135 gate pins the old message — do not break it.

### §2.6 Non-goals (all held)

`"scopes"` (Tier 2 — a later milestone); external import
maps (`src` — spec-forbidden, never fetch); dynamic
`import()` map interplay beyond `resolve_specifier` (it
goes through the same function, so it gets maps for free —
record, don't gate separately unless cheap); worker
import maps (workers share the loader — if they get maps
for free, record it like M135 §5.3; no worker-specific
work); `import.meta.resolve` changes (none — it already
calls `resolve_specifier`).

## §3. Implementation

1. **Map type + parse:** a small struct in `loader.rs` (or
   a new `import_map.rs` if it grows past ~150 lines —
   builder's call, say so in the eval doc) holding the
   `imports` entries (exact + prefix, insertion-ordered
   for longest-prefix matching; a `Vec` scanned per lookup
   is fine — maps are small). Parse with `serde_json` from
   the script element's text content. Validation per §2.4.
   Unit tests: exact, prefix longest-match, prefix value
   without trailing `/` ignored, non-string value ignored,
   invalid JSON → empty map, `null` → blocked marker,
   relative mapped value resolved against the document
   base URL. Count new tests explicitly — battery delta
   must be named, not discovered.
2. **Registration:** in `collect_scripts*` (`executor.rs`),
   collect `<script type="importmap">` elements in document
   order; register the first valid one into the loader's
   per-realm state before module entries run (§2.2). Second
   map / map-after-module → ignored + error recorded.
   The engine's `run_scripts` path must not need a second
   pass — registration at collection time is the design.
3. **Resolver hook:** `resolve_specifier` consults the map
   for bare specifiers per §2.5 (message rule included).
   The M135 `import.meta.resolve` binding needs NO change —
   verify that in a test (resolve a mapped bare specifier
   through `import.meta.resolve`).
4. **Engine tests (`runtime.rs`, module harness):** bare
   import via map resolves + the imported module's exports
   read back; prefix mapping resolves; longest prefix wins;
   `null` mapping throws TypeError on import; unmapped bare
   specifier throws the new message (map registered) vs the
   old message (no map registered); `import.meta.resolve`
   of a mapped bare specifier returns the mapped URL;
   relative mapped value resolves against the document URL.
5. **Fixture + jscompat:** extend
   `tests/jscompat-fixtures/module-loading.html` with an
   inline importmap BEFORE the module script (e.g.
   `"imports": { "my-lib": "./lib.js" }` — syntactic
   resolution needs no file, but the (B) check should
   import the mapped module for real: serve a tiny
   `lib.js` from the fixture server if the harness
   supports it — check how the existing `mod`/`dyn`
   fixture files are served; if a real mapped import is
   awkward, resolve-only via `import.meta.resolve` is the
   floor, and the gate (§4) does the real-import proving).
   Both `jscompat-bidi.mjs` and `jscompat-cdp.mjs`:
   replace the import-maps deferred line with a
   `check('(B) import maps', …)` asserting the mapped
   resolution. jscompat 73 → **74** passed, deferred 2 → 1.
6. **Docs:** results-doc import-maps row → PASS (M136),
   DEFERRED-list entry removed; matrix rows 98 + 100 notes
   corrected (resolve is no longer absent; row 98's "no
   import maps" now false too — check row 103's actual
   content and update the import-maps row, whatever its
   number is). Headline + §J narrative stay the 2026-11-22
   snapshot (M132 §7.7 re-baseline still open).

## §4. Gates

New gate scripts, one per driver (same shape as M132–M135):

- `crates/veyra-bidi/tests/client/puppeteer-import-maps-bidi.mjs`
- `crates/veyra-devtools/tests/client/playwright-import-maps.mjs`

8 checks each (suggested; the builder may merge/split with
a reason recorded in the eval doc, but the count must be
stated before the run). Each check is a page with an inline
importmap + module probes writing results into `#out` as
JSON (the M135 shape — each probe in its own try/catch):

1. Exact bare mapping: `import 'my-lib'` loads and its
   export reads back.
2. Prefix mapping: `import 'my-lib/sub.js'` resolves via
   the trailing-`/` entry and loads.
3. Longest prefix wins (two overlapping prefix entries).
4. `import.meta.resolve('my-lib')` returns the mapped URL
   (map consult through the M135 seam).
5. `null` mapping: importing it throws TypeError.
6. Unmapped bare specifier throws TypeError with the
   "not in import map" message (map IS registered).
7. Second importmap script is ignored (first map's mapping
   still wins).
8. Importmap AFTER the module script is ignored (the module
   that loaded before the map keeps the old behavior — the
   bare import in it throws).

Negative control (REQUIRED, run live on the unmodified tree):
**0/8 both**, first run, no gate correction. On the old tree
every bare import throws "not a callable function" (no
`resolve`) or the bare-specifier error — checks 1–4 fail on
missing values, check 6 fails on the message (old tree says
"no import maps", not "not in import map"), checks 7–8 fail
on the absence of map behavior. If any check passes on the
old tree, the gate is corrected BEFORE the fixed-tree run
and the correction is recorded (M112 precedent).

## §5. Deviations / follow-ups (open, recorded here)

- `"scopes"` (Tier 2) — not parsed, not gated.
- The M132 §7.7 results-doc headline re-baseline is still
  open; NOT this milestone.
- The M135 §5.4 0-arg `resolve()` WebIDL arity message is
  still open; NOT this milestone (do not bundle it in).

## §6. Verification (parent, after build)

Own runs: builds debug + release; gates 8/8 both + negctl
0/8 both (read in full); engine tests (new count named in
§3); battery (delta = the new test count, named);
regressions (+2 via the globs — 162 → 164); raw 16/16;
Gate 3 23/23; probes 11/11 both; old probe 3/3 (Wikipedia
flake → proof run if it appears); jscompat **74/0/1 both**.
Logs in `~/workspace/m136-logs/` (builder) and
`~/workspace/m136-logs-v/` (parent); drivers copied from
`m135-logs-v/`, `L=` updated in ALL FOUR drivers FIRST,
then diffed.
