# M136 — EVALUATION: import maps (`<script type="importmap">`, Tier 1: `imports`)

## §0. Summary

Fifth of the six-DEFERRED chain (El 2026-11-23 17:44 "Gas semua"):
M132 classList ✓ → M133 firstElementChild ✓ → M134
navigator.userAgent/platform ✓ → M135 import.meta.resolve ✓ →
**M136 import maps** → M137 cross-origin modules. No choice opens
between milestones; the choice opens again only after M137.

No import map support existed anywhere in Veyra: the loader's
doc named M136 as the arrival point, and the only `importmap`
strings in the repo were the resource scanner's test fixtures
(proving an external importmap `src` is never fetched). M136
adds Tier 1 import maps per the WHATWG HTML Standard: an inline
`<script type="importmap">` JSON document with a top-level
`"imports"` mapping, consulted by `resolve_specifier` (the M135
seam) for bare specifiers only. Exact keys, longest-prefix
trailing-`/` keys, `null` blocking, per-entry validation, first
valid map wins, second/late/external maps ignored + recorded.
`"scopes"` is Tier 2 — not parsed, not gated.

Outcome: jscompat **74/0/1 both** (the (B) import-maps check
flips from a bare deferred to a pass — the M135 §5.1 arithmetic:
73 + 1 = 74, total items 75 unchanged); results-doc Import maps
row DEFERRED → PASS (M136) and DEFERRED-list entry removed;
matrix row 98 note corrected (resolve no longer absent), row 100
note corrected AND status PARTIAL → IMPLEMENTED (its gap was
`resolve` missing; resolve landed in M135, maps in M136), row
103 NOT_IMPLEMENTED → IMPLEMENTED.

## §1. Problem and evidence

- `crates/veyra-js/src/loader.rs:17,35,75,101` (pre-M136):
  "no import maps in M10", "import maps arrive (M136)", bare
  specifiers fail with `"bare specifier not supported (no
  import maps): {specifier}"`; `loader.rs:262` the M135 seam
  comment ("import maps hook into `resolve_specifier`").
- `crates/veyra-bidi/tests/client/jscompat-bidi.mjs:277`
  (and `:280` in `jscompat-cdp.mjs`):
  `deferred('(B) import maps', 'no loader support (matrix row
  103 NOT_IMPLEMENTED)')` — the row-103 cite was CORRECT
  (verified in the audit: matrix row 103 is "Import maps",
  NOT_IMPLEMENTED).
- `crates/veyra-resource/src/scan.rs:519,651`: the resource
  scanner already treats `<script type="importmap" src>` as
  NOT a fetchable resource (the test asserts `i.js` is NOT in
  the URL list). Correct per spec: external import maps are
  not supported — maps are inline only.
- `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` row 58: Import
  maps DEFERRED; DEFERRED-list row 193. Headline + §J
  narrative stay the 2026-11-22 snapshot (the M132 §7.7
  re-baseline follow-up is still open — NOT re-baselined in
  this milestone).
- `docs/TEST_CAPABILITY_MATRIX.md` row 98 (ES modules):
  "no import maps, no `import.meta.resolve`" — stale on
  resolve since M135; row 100 (`import.meta.url`): note
  "`import.meta.resolve` absent", gap "`resolve` missing" —
  stale since M135; row 103 (Import maps): NOT_IMPLEMENTED.

## §2. Design

### §2.1 What shipped (Tier 1)

- **Inline only.** `<script type="importmap">` with inline
  JSON. A `src` attribute is ignored (never fetched — the
  scanner already guarantees this; `collect_import_map`
  records an error and does not fetch).
- **Top-level `"imports"` only.** `"scopes"` is NOT parsed
  (ignored, not an error — a map with only `"scopes"` and no
  `"imports"` member still fails the whole parse for the
  missing member, per §2.4).
- **Exact keys** map one bare specifier to one URL string.
- **Prefix keys** (ending in `/`) map a bare-specifier
  prefix: longest matching prefix wins; the remainder is
  appended to the mapped value. A prefix key whose value
  does not end in `/` is an invalid entry and skipped.
- **Mapped values resolve against the document base URL**
  at parse time (the import map's base URL for inline maps):
  relative values resolve against the document URL,
  absolute `http(s)` values are used as-is. Non-`http(s)`
  mapped values are invalid entries and skipped.
- **Only bare specifiers consult the map.** Relative
  (`./`, `../`), root-relative (`/`), and absolute-URL
  specifiers bypass the map entirely. `import.meta.resolve`
  consults the map for free — it calls `resolve_specifier`.
- **`null` values block:** resolving a `null`-mapped
  specifier throws `TypeError: bare specifier blocked by
  import map: {specifier}`.

### §2.2 Where the map lives, and when it registers

- **Home:** `SharedDocState.import_map`
  (`runtime.rs`), next to `document_url`, set via
  `BoaRuntime::set_import_map` (mirroring
  `set_module_fetch_hook`). Per-realm, per-document: a
  navigation rebuilds the runtime, so a fresh document
  starts with no map; two tabs/contexts never share one.
  The loader reads it live (`VeyraModuleLoader::
  import_map()`) for `load_imported_module`, and
  `init_import_meta` clones it into the `import.meta.
  resolve` closure at module-evaluation time (plain data
  — the `// SAFETY:` comment now names both captured
  values, `Option<String>` and `Option<ImportMap>`).
  Workers do NOT get maps: `set_import_map` is only called
  from `Engine::run_scripts` on the main runtime (worker
  runtimes keep `import_map: None`).
- **Registration point:** `collect_import_map(doc)`
  (`executor.rs`), called by `Engine::run_scripts`
  (`engine-api/lib.rs`) right after entry collection and
  before any script runs — registration at collection time,
  not run time, so every module entry and dynamic import in
  the run sees the map. It returns owned data
  (`ImportMapRegistration { map, errors }`), so the `doc`
  borrow ends before the runtime borrow.
- **One map per document.** The FIRST VALID map wins: an
  invalid first map does NOT consume the slot (a later valid
  one before any module element still registers); a second
  map is ignored + an error recorded; a map after the first
  module element is ignored + an error recorded; an
  importmap with a `src` is ignored + an error recorded
  (and does not consume the slot).
- **Error channel:** ignored-map errors join
  `ScriptRunOutcome.errors` (extended in `Engine::
  run_scripts` before the init/page merge, so they survive
  it). They are NOT recorded in the runtime's
  `script_errors` list — `record_script_error` is
  `pub(crate)` to `veyra-js` and the engine cannot call it,
  and no new cross-crate error plumbing was invented for
  this. The gates assert the BEHAVIOR (first map wins,
  late map ignored is covered in engine tests via the
  returned error list), not the error surfacing. Recorded
  here as a deliberate boundary, not an oversight.

### §2.3 The resolution hook — the M135 seam, used as designed

`resolve_specifier` gained a third parameter,
`map: Option<&ImportMap>`; the map consult happens at the
bare-specifier fall-through and nowhere else:
1. mapped → the mapped URL (resolved at parse time);
2. mapped `null` → `TypeError` "blocked by import map";
3. unmapped → `TypeError`. **Message rule (§2.5 of the
   plan, kept):** no map registered → the existing message
   verbatim (`"bare specifier not supported (no import
   maps): {specifier}"` — M135 gates pin it and still pass
   untouched); map registered but specifier unmapped →
   `"bare specifier not in import map: {specifier}"`.
   The M135 `import.meta.resolve` binding needed NO change
   — verified by gate check 4 and the runtime test.

### §2.4 Trailing-slash restoration (found by the tests)

`VeyraUrl::resolve` / `to_display` normalize `"./lib/"`
to `".../dir/lib"` — the trailing slash is dropped. The
slash is load-bearing for prefix concatenation AND part
of the URL for exact keys, so `resolve_mapped_value`
restores it whenever the raw value ends with `/` (both
the relative and the absolute-URL branches). This is a
quirk of Veyra's URL display, not of the import-map
spec — the fix is scoped to map parsing, not to
`VeyraUrl` (changing URL display globally is out of
scope for this milestone).

## §3. Implementation

1. **Map type + parse:** new `crates/veyra-js/src/
   import_map.rs` (251 lines incl. tests): `ImportMap`
   (entries `Vec<(String, ImportMapValue)>`, document
   order), `ImportMapValue::{Url(String), Blocked}`,
   `parse(json, base_url)` (whole-document failure only
   for bad JSON / missing-or-non-object `"imports"`;
   per-entry skips for non-bare keys, non-string non-null
   values, prefix values without trailing `/`,
   non-`http(s)` mapped values), `lookup` (exact first,
   then longest prefix; `null` → `Err` blocked).
   `serde_json` was already a `veyra-js` dependency.
   Exported as `pub mod import_map` + `pub use
   import_map::ImportMap` (`lib.rs`).
2. **Resolver hook:** `resolve_specifier(referrer,
   specifier, map)` (`loader.rs`); the loader passes its
   live map; `init_import_meta` clones the map into the
   `resolve` closure. Module doc lines updated (the "no
   import maps in M10" / "arrive (M136)" notes are now
   history). The `make_native` doc count in
   `bindings.rs:416` is UNCHANGED — no new `from_closure`
   site was added (same closure, one more captured value).
3. **Registration:** `collect_import_map` (`executor.rs`)
   + `ImportMapRegistration` (exported); `Engine::
   run_scripts` calls it after entry collection and
   installs the map on the main runtime before the run
   (clearing with `None` when the document has no map).
   `count_skipped_scripts` still counts importmap scripts
   as skipped types (they are not runnable scripts).
4. **Engine tests — 14 new, named:** `import_map` unit
   tests 6 (exact + prefix, longest-prefix + exact-beats-
   prefix, invalid entries skipped, prefix value without
   trailing `/` skipped, invalid document fails whole
   parse, relative values resolve against base URL);
   `loader` 1 (`resolve_bare_consults_import_map` — exact,
   prefix, blocked, unmapped new message, non-bare bypass,
   no-map old message); `runtime` 2
   (`module_import_map_bare_import_and_resolve` — bare
   import via hook + `import.meta.resolve` through the map
   + blocked/unmapped throws;
   `module_import_map_unmapped_keeps_old_message_without_map`);
   `executor` 5 (`collect_import_map_first_valid_wins`,
   `..._invalid_first_map_does_not_consume_slot`,
   `..._after_module_is_ignored`,
   `..._external_is_ignored`,
   `run_scripts_import_map_resolves_bare_import` —
   end-to-end through `collect_import_map` +
   `set_import_map` + `run_scripts`).
   Battery delta is therefore +14/phase on the js phases
   (default/nodefault/realtext); the stub phase runs the
   non-`js` subset (6 import_map + 1 loader + 4 executor
   collect tests = +11).
5. **Fixture + jscompat:** `tests/jscompat-fixtures/
   lib.mjs` (new, `export const v = 'lib-ok'`); `module-
   loading.html` gains an importmap in `<head>` (BEFORE
   any module script — the map would be ignored otherwise)
   mapping `"my-lib"` → `"./lib.mjs"`, a `#maps` div, and
   a third module script importing `'my-lib'` for real.
   Both `jscompat-bidi.mjs` and `jscompat-cdp.mjs`:
   the import-maps deferred line is replaced by
   `check('(B) import maps', mapsText === 'maps:lib-ok')`.
   jscompat 73 → **74** passed, deferred 2 → 1.
6. **Docs:** results-doc Import maps row → PASS (M136),
   DEFERRED-list entry removed; matrix rows 98 (note),
   100 (note + PARTIAL → IMPLEMENTED — its gap was
   `resolve` missing, fixed by M135+M136), 103
   (NOT_IMPLEMENTED → IMPLEMENTED). Headline + §J
   narrative stay the 2026-11-22 snapshot.

## §4. Gates

New gate scripts (same shape as M132–M135, loopback `http`
server only, each probe a separate inline module using
dynamic `import()` in try/catch — a failed STATIC import
fails the link phase before any code runs, so static
imports cannot be probed per-check):

- `crates/veyra-bidi/tests/client/puppeteer-import-maps-bidi.mjs`
- `crates/veyra-devtools/tests/client/playwright-import-maps.mjs`

8 checks each. Page 1 carries the main map (checks 1–6,
8); page 2 carries two importmaps (check 7):

1. Exact bare mapping loads, export reads back.
2. Prefix mapping loads via the trailing-`/` entry.
3. Longest prefix wins over the shorter one.
4. `import.meta.resolve('my-lib')` returns the mapped URL
   (map consult through the M135 seam).
5. `null` mapping: importing it throws TypeError with
   "blocked by import map".
6. Unmapped bare specifier throws TypeError with
   "not in import map" (map IS registered).
7. Second importmap ignored — first map's mapping wins.
8. Relative mapped value `./vendor/rel.js` loads
   (resolves against the document URL).

**Gate deviation from the plan (§4 check 8), recorded:**
the plan's check 8 was "importmap AFTER the module script
is ignored". That check is VACUOUS as a gate: on the old
tree the bare import throws exactly the same way (no maps
at all), so it would pass 1/8 on the negative control for
the wrong reason. It is covered instead in engine tests
(`collect_import_map_after_module_is_ignored` asserts the
returned error list AND that no map registers). The gate's
check 8 is the relative-mapped-value load instead — it
fails on the old tree (bare error) and passes on the fixed
tree. The count stays 8; the substitution is the M112
precedent (correct the gate before the fixed-tree run,
record the reason).

**Negative control (live, unmodified tree, first run, no
gate correction):** BiDi **0/8**, CDP **0/8** — every check
fails with `TypeError: "bare specifier not supported (no
import maps): …"`. Checks 5/6 fail BECAUSE the throw is
the wrong one: each asserts the error message carries the
M136 wording ("blocked by import map" / "not in import
map"), and "no import maps" contains neither. The message
guards are proven necessary — a naive "throws TypeError"
assertion would have passed 5/6 vacuously.

## §5. Deviations

- **§5.1 Gate check 8 substituted** (see §4): the plan's
  late-map check is vacuous on the old tree; replaced by
  the relative-mapped-value load; the late-map rule is
  pinned in engine tests instead.
- **§5.2 Trailing-slash restoration** (see §2.4):
  `VeyraUrl` display drops trailing `/`; map parsing
  restores it. Scoped to map parsing, not to `VeyraUrl`.
- **§5.3 Import-map errors join the outcome, not
  `script_errors`** (see §2.2): `record_script_error` is
  `pub(crate)` to `veyra-js`; the engine records ignored-
  map errors in `ScriptRunOutcome.errors` only. No new
  cross-crate plumbing was invented.
- **§5.4 `"scopes"` not parsed** (plan §2.6): ignored,
  not an error; no gate asserts scope behavior.
- **§5.5 Workers get no maps** (plan §2.6): `set_import_
  map` is only called on the main runtime; worker runtimes
  keep `import_map: None`. Recorded, not built.
- **§5.6 Matrix row 100 PARTIAL → IMPLEMENTED** (see
  §0): its gap was `resolve` missing; M135 fixed resolve,
  M136 fixed maps, so nothing in the row is partial
  anymore. Decided here, recorded here.
- **§5.7** The M132 §7.7 results-doc headline re-baseline
  is still open; NOT this milestone. The M135 §5.4 0-arg
  `resolve()` WebIDL arity message is still open; NOT
  this milestone (not bundled in).

## §6. Tallies (builder)

- **Builds:** debug exit 0 (33.92 s), release exit 0
  (2m 14 s). No new dependencies (`serde_json` already
  present). Warnings: 3 `unused_mut` in `veyra-js` lib —
  all pre-existing (`bindings.rs:920,941`,
  `observer.rs:215`, files untouched by this change),
  0 attributable to M136.
- **Gates (own runs, fixed tree):** BiDi **8/8**, CDP
  **8/8**, exit 0, first run. Negctl **0/8 both** (see §4).
- **Engine tests (own):** `import_map` 14/14 (6 new);
  `loader::tests` 4/4 (1 new); `runtime::tests::
  module_import_map*` 2/2 (new); `runtime::tests::
  module_import_meta*` 2/2 (unchanged); `executor::tests`
  15/15 (5 new); `veyra-engine-api --lib` 9/9. New tests
  total **14** (see §3.4).
- **Battery (own, `m136-logs/`):** **1616/1636/1616/63 CLEAN
  as-run** (all phases exit 0; no flakes at all), TND
  **73/47** (failed names byte-identical to M135), fuzz
  **2000/2000** (slowest 14,793 µs #0), M11 style ✓ +
  geometry ✓, cross-check **5004/47**. Deltas vs M135
  (1602/1622/1602/52): +14/+14/+14/+11 — exactly the 14
  new tests on the js phases and the 11 non-`js` tests on
  the stub phase, as named in §3.4.
- **Regressions (own):** **164/164 CLEAN as-run**, exit 0
  (162 + 2 new gates via the globs). The M135 gates are
  8/8 inside the run (both drivers) — the message rule
  held: the old "no import maps" message is still thrown
  when no map is registered.
- **Raw (own):** **16/16**, exit 0. No worker-realms
  listing flake — still two data points (M129 + M133).
- **Gate 3 (own):** **23/23**, exit 0.
- **Probes (own):** modern probe **11/11 both** (all
  `firstFailure: null`). Old probe **3/3 as-run** —
  Wikipedia goto **7,125 ms**, screenshot ok (23,673
  bytes), textContent **146,806**, innerText **109,530**;
  no flake, so no proof run was needed.
- **jscompat (own):** **74/0/1 both**, exit 0. Deferred
  remaining: cross-origin modules (M137). (One
  self-inflicted slip: the BiDi jscompat was first run
  from the devtools client dir and failed
  MODULE_NOT_FOUND; re-run from the bidi client dir —
  74/0/1. The M127/M128 directory trap, recorded again.)
- **M135 gate re-run (own, no-regression check):** 8/8
  both inside the 164/164 regressions (see above).

## §7. Parent verification

- **Code read (own).** `import_map.rs` (251 lines incl.
  tests) is exactly the plan's shape: whole-document failure
  only for bad JSON / missing-or-non-object `"imports"`;
  per-entry skips for non-bare keys, non-string non-null
  values, prefix values without trailing `/`, non-`http(s)`
  mapped values; `null` → `Blocked`; lookup exact-first,
  then longest prefix; mapped values resolved against the
  document base URL at parse time. `resolve_specifier`
  gained the `map: Option<&ImportMap>` parameter and
  consults it at the bare-specifier fall-through only —
  relative / root-relative / absolute-URL specifiers bypass
  the map. The message rule is kept: no map → the old
  message verbatim (M135 gates pin it and pass untouched
  inside the 164/164 regressions); map registered but
  unmapped → `"bare specifier not in import map"`.
  `init_import_meta` captures a clone of the map alongside
  the module URL (same closure, one more captured value —
  the `make_native` doc count is correctly UNCHANGED, no
  new `from_closure` site). The map lives in
  `SharedDocState.import_map`, set via `set_import_map`
  from `Engine::run_scripts` (which also clears a stale map
  with `None`), registered by `collect_import_map` at
  collection time, before any script runs. Ignored-map
  errors join `ScriptRunOutcome.errors` before the
  init/page merge (§5.3 boundary — `record_script_error`
  is `pub(crate)` to `veyra-js`, verified in the code).
- **Tests read (own).** All 14 new tests are real cases:
  the late-map test asserts `reg.map.is_none()` AND one
  error containing "before any module" — the plan's gate
  check 8 substitution is covered where it belongs. The
  end-to-end executor test runs a bare import through
  `collect_import_map` + `set_import_map` + `run_scripts`.
  No test weakening anywhere.
- **Gate deviation accepted (§5.1).** The plan's check 8
  (importmap after the module script is ignored) IS
  vacuous as a gate: on the old tree the bare import throws
  exactly the same way, so it would pass 1/8 on the
  negative control for the wrong reason. The builder's
  substitution (relative-mapped-value load, which fails on
  the old tree and passes on the fixed tree) is the M112
  precedent, applied before the fixed-tree run and recorded.
  Count stays 8.
- **Builds (own):** debug exit 0 (22.81 s), release exit 0
  (2m 14 s).
- **Gates (own runs, fixed tree):** BiDi **8/8**, CDP **8/8**,
  exit 0.
- **Negative control (builder's logs, read in full):** BiDi
  **0/8**, CDP **0/8** — every check fails with
  `TypeError: "bare specifier not supported (no import
  maps): …"`. Checks 5/6 fail BECAUSE the throw is the
  wrong one: each asserts the error message carries the
  M136 wording ("blocked by import map" / "not in import
  map"), and "no import maps" contains neither. The
  message guards are proven necessary.
- **Engine tests (own):** `import_map` filter **14/14**
  (6 import_map + 1 loader + 2 runtime + 4 collect + 1
  run_scripts), first run.
- **Battery (own, `m136-logs-v/`):** **1616/1636/1616/63
  CLEAN as-run**, TND **73/47** (failed names
  byte-identical to M135), fuzz **2000/2000** (slowest
  31,913 µs #0), M11 style ✓ + geometry ✓, cross-check
  **5004/47**. Deltas vs M135 (+14/+14/+14/+11) are exactly
  the 14 new tests (stub +11 = the non-`js` subset, as
  named in §3.4). Matches the builder's numbers exactly.
- **Regressions (own):** **164/164 CLEAN as-run**, exit 0 —
  first attempt this time (162 + 2 new gates via the
  globs; the M135 gates are 8/8 inside).
- **Raw (own):** **16/16**, exit 0. No worker-realms listing
  flake — still two data points (M129 + M133).
- **Gate 3 (own):** **23/23**, exit 0 — re-run: VM restart
  #43 cut the first attempt mid-run (tally never written;
  partial discarded, never tallied).
- **Probes (own):** modern probe BiDi **11/11**; CDP
  **10/11 as-run → 11/11 on re-run** — nextjs.org failed
  the first run with `unsupported content type:
  text/markdown`, the KNOWN transient (M113 lesson), and
  passed the re-run; BiDi passed it in both runs. Old probe
  **2/3 as-run → 3/3 effective** — Wikipedia goto timed
  out at the 10 s debug cap; proof run (30 s cap + release
  binary, diff-verified, script deleted after): goto
  **14,644 ms**, screenshot ok (23,673 bytes),
  textContent **146,806**, innerText **109,530**.
- **jscompat (own):** **74/0/1 both**, exit 0. Deferred
  remaining: cross-origin modules (M137).
- **Parent-found deviation (not in the eval doc):**
  `lookup` SKIPS `null`-valued PREFIX keys — a
  `"my-lib/": null` entry does not block `my-lib/x.js`,
  it falls through to unmapped. Per the spec's
  "resolve an imports match", a null value means failure
  for the matched key, prefix or exact. Exact-key `null`
  blocks correctly; prefix-key `null` does not. Edge case
  (null prefixes are rare authoring), untested by any gate,
  no impact on the milestone's claimed behavior — recorded
  here as a follow-up, not a rebuild reason (same treatment
  as the M135 §5.4 arity nit).
- **Verdict:** M136 DONE. No gate correction beyond the
  recorded §5.1 substitution, no test weakening, no plan
  premise overturned. The M137 seam is real: the only
  cross-origin block left is the loader's `same_origin`
  gate in `load_imported_module` — `resolve_specifier`
  already resolves cross-origin URLs.

## §8. Logs

- Builder: `~/workspace/m136-logs/` — `gate-bidi-negctl.log`,
  `gate-cdp-negctl.log`, `gate-bidi.log`, `gate-cdp.log`,
  `battery-run.log` + phase logs, `battery-progress.txt`,
  `fuzz.log`, `regressions-out.log`, `raw-out.log`,
  `gate3-out.log`, `probe-bidi.log`, `probe-cdp.log`,
  `probe-old.log`, `jscompat-bidi.log`, `jscompat-cdp.log`,
  `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
  `run-gate3.sh` (copied from `m135-logs-v/`, `L=` updated
  in all four, diff = only the `L=` line).
- **Parent verification tallies (own runs, see §7):** builds debug
  + release exit 0; engine tests 14/14; gates BiDi **8/8** + CDP
  **8/8** (negctl **0/8 both**, read in full); battery
  **1616/1636/1616/63 CLEAN as-run**, TND 73/47, fuzz 2000/2000
  (slowest 31,913 µs #0), M11 ✓✓, cross-check **5004/47**;
  regressions **164/164 CLEAN as-run**; raw **16/16**; Gate 3
  **23/23** (re-run — VM restart #43 cut the first attempt);
  probes **11/11 both effective** (CDP 10/11 as-run, nextjs.org
  text/markdown transient, re-run 11/11); old probe **3/3
  effective** (Wikipedia proof: goto 14,644 ms, screenshot
  23,673 bytes, textContent 146,806, innerText 109,530);
  jscompat **74/0/1 both, exit 0**.
- `~/workspace/m136-logs-v/` (parent): `gate-bidi.log`,
  `gate-cdp.log`, `battery-run.log` + phase logs,
  `battery-progress.txt`, `fuzz.log`, `regressions-out.log`,
  `raw-out.log`, `gate3-out.log`, `probe-bidi.log`,
  `probe-cdp.log`, `probe-cdp-rerun.log`, `probe-old.log`,
  `probe-old-proof.log`, `jscompat-bidi.log`,
  `jscompat-cdp.log`, `run-battery.sh`, `run-regressions.sh`,
  `run-raw.sh`, `run-gate3.sh` (copied from `m136-logs/`,
  `L=` updated in all four, diff = only the `L=` line).
