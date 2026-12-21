# M173 — Import-map `"scopes"` + worker import maps — Evaluation

Chain item 17. Plan: `docs/M173_PLAN.md`.
Parent audit: 2026-12-07 ~19:35 WIB (repo + live HTML Standard text).
Builder logs: `~/workspace/m173-logs/`. Parent logs: `~/workspace/m173-logs-v/`.

## §1 Goal and scope

M173 closes the M136 Tier 2 line: the `"scopes"` member of an
import map is parsed and honored for documents (Window). The
second half of the item name — worker import maps — is closed
by evidence, not by building it: the live HTML Standard
§8.1.5.1 step 5 uses the import map ONLY when the global
object implements `Window`, so a worker's import map is empty
by spec. The worker half is a deliberate spec non-gap, pinned
by gate checks 16–17 (bare specifier throws in a worker even
when the document has a map; URL-like imports still resolve).

Deliberately OUT: multiple import maps merging (first valid
map wins, unchanged); URL-like keys in maps; URL-like
specifier remapping; the `"integrity"` member; shared/service
workers, worklets; a Veyra-extension worker import map.

## §2 Live HTML Standard text (parent's read, 2026-12-07)

- §8.1.5.1 step 4–5: import map starts empty; set from the
  global object's import map ONLY when the global implements
  `Window`.
- Step 10: scopes tried most- to least-specific (scope prefix
  equals the serialized base URL, or ends with `/` and is a
  code-unit prefix of it); first non-null imports-match wins.
- Step 11: no scope match → top-level `"imports"`. Step 12:
  still null → *asURL* (URL-like). Step 14: else `TypeError`.
- "Resolve an imports match": exact key wins; a `null`
  resolutionResult throws immediately (whole algorithm ends,
  no fallback); prefix keys need the key to be a code-unit
  prefix of the normalized specifier and *asURL* null-or-special.
- §8.1.5.2: specificity by code-unit less-than ordering;
  the spec's example table (`/scope1/` → all top-level;
  `/scope2/` → `a` scoped, `b`/`c` top-level;
  `/scope2/scope3/` → `a` from `/scope2/`, `b` from
  `/scope2/scope3/`, `c` top-level). Both `"imports"` and
  `"scopes"` are optional members.

## §3 Builder results

All 11 phases done, zero `phase-*.failed`; driver ALL DONE
14:38:56 WIB. Tally: `~/workspace/m173-logs/builder-verification-tally.txt`.

- **Builds:** debug exit 0 (52.82 s initial; touch-forced
  rebuild 22.91 s reproduced the debug sha exactly), release
  exit 0 (3 m 00 s; rebuild 3 m 02 s reproduced the release sha
  exactly). Binaries saved in `~/workspace/m173-logs/`:
  debug `149779dce0396994866d35881c5869d2e07e5367e07289599c4bf8de6de114a8`,
  release `88e164ef32aab90f30eb9a239e8ef51679884e55dfcd868cd717e77569687d1a`
  (`shas.txt`; `verification-progress.txt`: "both shas reproduced
  exactly"). 9 warnings in the `veyra-js` lib, none in the
  M173-touched files (`import_map.rs`, `loader.rs`) — all
  pre-existing (unused import / `unused_mut` / dead code in
  `events.rs`, `bindings.rs`, `observer.rs`, `headers.rs`,
  `form.rs`, `collection_bindings.rs`).
- **Gate** `puppeteer-import-map-scopes-bidi.mjs`: **15/15
  discriminating + 3/3 nondiscriminating (18/18)**, exit 0;
  smoke and verify runs produce identical JSON. One `veyra both`
  process; every check runs via Puppeteer/BiDi + Playwright/CDP
  on the same tab and passes only when both agree.
- **Negctl** vs the M172 binary
  (`~/workspace/m172-logs-v/veyra-debug-m172`): **0/15
  discriminating** (all 15 named failed), exit 1; the 3
  nondiscriminating checks [15, 17, 18] passed 3/3 on both
  binaries. Smoke and verify identical.
- **Gates-prev** all green: M153 44/44, M163 13/13, M164-raw
  12 steps, M164 2 steps, M165 10/10, M166 14/14, M167 14/14,
  M168 17/17, M169 17/17, M170 28/28, M171 18/18, M172 18/18,
  M120 BiDi/CDP/raw green, cors-fetch 32/32.
- **Battery** (per-crate `test result:` sums): default **1918/0**,
  realtext **1938/0**, nodefault **1917/1**, stub **83/0**,
  TND **104 passed / 47 expected failures** (failed set
  byte-identical to the canonical list — diff empty), fuzz
  **2000/2000, 0 panics**, slowest 11352 µs (#0), m11 style +
  geometry exit 0. The nodefault sole failure is
  `layout::tests::m12_probe_layouts_stay_out_of_phases` — the
  standing m12 flake, same as M172's default failure; effective
  nodefault 1918/0. No isolated re-run of it in the builder
  logs (parent to adjudicate). Cross-check
  1918 + 1938 + 1918 + 83 + 104 = **5961**. The battery phase
  was interrupted mid-run and resumed by the watchdog
  (START 13:00:41, resume START 13:51:10, DONE 14:07:02); the
  first default run exited 101 at 13:15:44 but its log was
  overwritten by the resumed run, so that failure's detail is
  lost — the resumed default run is 1918/0.
- **Regressions 240/240** (239 + the new M173 gate script),
  **raw 17/17**, **Gate 3 23/23**.
- **jscompat:** BiDi **80/0/0**, CDP **80/0/0**, both **6/6**,
  all exit 0.
- **Lib:** `veyra-js` **352/352**, workspace **995/0**
  (total 1347). Engine tests: `import_map` 26/26, `loader`
  5/5, `module_` 44/44.
- **Matrix: 198 rows / 88 VERIFIED**, counted independently
  in `TEST_CAPABILITY_MATRIX.md` and
  `TEST_CAPABILITY_STATE.json` — compositions identical
  (VERIFIED 88, IMPLEMENTED 90, NOT_IMPLEMENTED 15, BLOCKED 2,
  PARTIAL 3). The new M173 row is VERIFIED in both files; the
  Import maps row carries the scopes note in both.
- **CDP: 92 methods / 16 domains**, 17 events.
- **Probes were NOT run by the builder driver** (no probe
  section in the tally) — deferred to parent verification
  (plan §3 targets modern 34/36 both drivers, old 3/3).

## §4 Design (builder)

- `ImportMap` gains a `scopes` field (`import_map.rs:45`):
  `(scope-prefix URL, scope entries)` pairs, sorted
  most-specific-first (longest prefix) at parse time
  (`:115`). Both `"imports"` and `"scopes"` are optional
  members; parse `Err`s only on bad JSON, a non-object member
  when present, or neither member present. Scope keys are
  URLs, resolved against the map's base URL AT PARSE TIME via
  `resolve_scope_prefix` (`:250`); an invalid scope key skips
  that whole scope entry, a non-object scope value skips that
  scope entry. Scope entries are parsed by the same
  `parse_entry` as top-level entries (bare-specifier keys
  only — the M136 key rule is unchanged).
- `lookup(specifier, referrer)` (`:136`): iterate scopes in
  sorted order; `scope_matches` (`:212`) is true when the
  prefix equals the referrer URL, or ends with `/` and is a
  code-unit prefix of it (a prefix without a trailing slash
  that merely starts the referrer, e.g. `/scope2` vs
  `/scope2x/r.mjs`, does NOT match). `lookup_entries` per
  scope reuses the M136 rules (exact beats prefix, longest
  prefix wins, `null` blocks — the `Err` propagates with `?`,
  so a matching `null` throws immediately with NO fallback).
  A scope with no entry for the specifier falls through
  (`None => continue`); with no matching scope, top-level
  `"imports"` is tried (spec step 11).
- `resolve_specifier` (`loader.rs:131`) passes the referrer
  into `map.lookup`; `import.meta.resolve` uses the same seam
  (`init_import_meta` reads through `import_map()`), so it is
  scope-aware in documents and empty in workers.
- **Worker gate:** `VeyraModuleLoader::new_worker`
  (`loader.rs:236`) sets `is_worker: true`; `import_map()`
  (`:330`) returns `None` for workers and clones the shared
  state's map otherwise. The gate lives at the one reader, not
  in the shared state (which the document's loader still
  needs). URL-like imports in workers still resolve (that path
  never consults a map). Runtime test
  `module_worker_import_map_is_empty` (`runtime.rs:7631`)
  pins the empty worker map.
- **M136 assert reversed:** a scopes-only map is now valid —
  test `scopes_only_map_resolves_and_top_level_fails`
  (`import_map.rs:744`; comment at `:499`: "M173 REVERSES
  the M136 answer"). Six new scope engine tests
  (`:565`, `:614`, `:659`, `:690`, `:718`, `:744`).
- **Gate harness:** two builder harness bugs were found and
  fixed during the build — a double top-level mapping in
  checks 10/11, and the `__r` global overwritten across
  modules in check 12. The engine was correct in both cases
  (proven by separate probes); the probe files were deleted.
  Checks 4/10/11 are bundled with a scope-positive control
  (the same check also asserts a scoped resolution the old
  binary cannot produce), which is what makes them genuinely
  discriminating (see §5, finding id 101).

## §5 Deviations (builder)

- **D1 (plan): scopes apply to bare specifiers only.** A
  URL-like specifier (`./`, `../`, `/`, absolute URL) never
  consults any scope map — `resolve_specifier` returns on the
  URL-like path before the map lookup. As planned.
- **D2 (plan): scope-prefix matching by string prefix of the
  serialized referrer URL** (`scope_matches`,
  `import_map.rs:212`). As planned.
- **D3 (plan): no "resolved module set".** The first-valid-map
  rule is unchanged; multiple import maps are still OUT. As
  planned.
- **D4 (NEW — finding id 100): the M172 binary leaked the
  document's import map into workers via shared
  `SharedDocState`.** M136 §5.5's "worker runtimes keep
  `import_map: None`" was true only narrowly (`set_import_map`
  is never called on a worker runtime); a live probe on the
  M172 binary showed a worker's bare `import('my-lib')`
  RESOLVING to `lib-ok` through the shared state. Fixed in
  M173 by the worker-loader gate (`loader.rs` `new_worker` /
  `import_map()`), NOT by touching shared state. This is a bug
  fix, not a feature: it makes workers have NO map, per spec
  step 5. The fix is what makes gate check 16 discriminating.
- **D5 (NEW — finding id 101): negctl-set correction.** The
  plan's §4 premise was wrong twice, both fixed by live probes
  on the M172 binary: (a) check 16 IS discriminating — the
  M172 binary did NOT throw for bare specifiers in workers
  (the D4 leak); (b) checks 4, 10, 11, 15 pass VACUOUSLY on
  the old binary — 4 (top-level fallback needs no scopes), 10
  and 11 (an unmapped specifier rejects with or without
  scopes), 15 (no-map behavior predates scopes). Checks 4/10/11
  were bundled with a scope-positive control (the same check
  also asserts a scoped resolution the old binary cannot
  produce), making them genuinely discriminating; check 15
  stays a pure regression pin on pre-existing behavior and is
  non-discriminating. Final sets: discriminating 15 checks
  {1–14 except 15, plus 16}; nondiscriminating [15, 17, 18].
  Negctl target 0/15 over the discriminating checks.

## §6 Follow-ups (builder)

Plan §6 items, all still open:

- Multiple import maps merging (spec §8.1.5.2 merge rules;
  first-valid-map rule unchanged in M173).
- URL-like keys in maps + URL-like specifier remapping
  (M136 limitation, unchanged).
- `"integrity"` member (module SRI; Veyra does no module SRI).
- A Veyra-extension worker import map — only if El orders it.
  El confirmed 2026-12-07 19:38 WIB ("jangan ngelawan spek"),
  so the extension stays out unless he reopens it. Worker
  import maps remain a deliberate spec non-gap (HTML §8.1.5.1
  step 5 Window gate).
- M135 §5.4: 0-arg `import.meta.resolve()` WebIDL arity
  message (still open).
- M132 §7.7: results-doc headline re-baseline (still open).

New from M173:

- **Battery-resume log overwrite:** when the watchdog resumes
  an interrupted battery run, the resumed sub-phase overwrites
  the interrupted run's log, losing the first run's failure
  detail (M173: first default run exited 101 at 13:15:44, detail
  unrecoverable). Driver follow-up: preserve interrupted-run
  logs on resume (e.g. rename to `*.interrupted.log`).
- **Live probes not run by the builder driver** (no probe
  section in the tally); parent verification to run them
  (modern 36-site BiDi/CDP + old 3-site).

## §7 Parent verdict

**Verdict: PASS.** Parent verification ran all 11 phases independently
(logs `~/workspace/m173-logs-v/`, driver ALL DONE 23:18 WIB, exit 0)
and reproduced every builder number that matters, plus the live probes
the builder did not run. No new engine finding; no regression.

Parent-measured numbers (all from the parent logs, not the builder's):

- **Builds:** touch-forced debug + release rebuilds reproduced the
  builder shas exactly — debug
  `149779dce0396994866d35881c5869d2e07e5367e07289599c4bf8de6de114a8`,
  release
  `88e164ef32aab90f30eb9a239e8ef51679884e55dfcd868cd717e77569687d1a`
  (`verification-progress.txt`: "both shas reproduced exactly").
- **Gate** `puppeteer-import-map-scopes-bidi.mjs`: **15/15
  discriminating + 3/3 nondiscriminating (18/18)**, exit 0.
- **Negctl** vs the M172 binary: **0/15 discriminating** (all 15
  named failed), nondiscriminating [15, 17, 18] passed 3/3, exit 1.
- **Gates-prev** all green: M153 44/44, M163 13/13, M164-raw 12,
  M164 2, M165 10/10, M166 14/14, M167 14/14, M168 17/17,
  M169 17/17, M170 28/28, M171 18/18, M172 18/18, M120 BiDi/CDP/raw
  green, cors-fetch 32/32.
- **Battery:** default **1918/0**, realtext **1938/0**, nodefault
  **1918/0**, stub **83/0**, TND **104 passed / 47 expected
  failures** (failed set byte-identical to the canonical list —
  diff empty), fuzz **2000/2000, 0 panics** (slowest 15293 µs #0),
  m11 style + geometry exit 0 (hashes unchanged). Cross-check
  1918 + 1938 + 1918 + 83 + 104 = **5961**. Note: the parent
  nodefault run had NO m12 failure at all, so no isolated rerun
  was needed — the builder's nodefault 1917/1 (standing m12
  flake) simply did not reproduce here.
- **Regressions 240/240, raw 17/17, Gate 3 23/23.**
- **jscompat:** BiDi **80/0/0**, CDP **80/0/0**, both **6/6**,
  all exit 0.
- **Lib:** `veyra-js` **352/352**, workspace **995/0** (total 1347).
- **Matrix: 198 rows / 88 VERIFIED**, counted independently by the
  parent in both `TEST_CAPABILITY_MATRIX.md` and
  `TEST_CAPABILITY_STATE.json` — compositions identical (VERIFIED
  88, IMPLEMENTED 90, NOT_IMPLEMENTED 15, BLOCKED 2, PARTIAL 3).
  The M173 row is VERIFIED in both files.
- **CDP: 92 methods / 16 domains** (109 strings − 17 events).
- **Probes** (parent-run, builder did not run them): modern BiDi
  **34/36**, modern CDP **34/36**, old probe **3/3**. The two
  failures on both drivers are `acid3` and
  `uitestingplayground`, both failing at `goto` with a TLS
  "invalid peer certificate" error — the known site-side cert
  rejections, same as M172; the rejection is correct behavior,
  not a Veyra bug. The M172 html5test CDP screenshot flake did
  NOT reproduce this run (html5test passed on both drivers).

Adjudications:

1. **Worker import maps are a spec non-gap, confirmed.** The
   parent re-read the live HTML Standard §8.1.5.1 step 5: the
   import map is set from the global object ONLY when it
   implements `Window`. A dedicated worker's map is empty by
   spec. El confirmed 2026-12-07 ("jangan ngelawan spek"): no
   Veyra-extension worker import map is built. This item is
   closed, not skipped or deferred — it becomes a real gap only
   if the spec changes.
2. **D4 — the M172 worker-map leak — confirmed and fixed.**
   Parent code read: `loader.rs:330–335` returns `None` from
   `import_map()` when `is_worker`, at the one reader; the doc
   comment at `:310–329` records the M136 §5.5 correction
   plainly (the old claim was true only narrowly — `set_import_map`
   is never called on a worker runtime — while the shared state
   fed the document's map to the worker's loader). Behavior
   proves it: gate check 16 is discriminating — the M172 binary
   resolves the worker's bare import, the M173 binary throws
   `TypeError`. Engine test `module_worker_import_map_is_empty`
   (`runtime.rs:7631`) pins the empty worker map, and
   `init_import_meta` reads through the same method, so
   `import.meta.resolve` in a worker is empty too. The earlier
   M136 §5.5 account was wrong in this narrow sense; the M173
   DONE report states the correction. This was a bug fix that
   makes workers have NO map, not a feature.
3. **D5 — negctl-set correction — accepted.** The plan's §4
   premise (0/16, nondiscriminating [16, 17]) was wrong twice
   and the evidence replaces it: check 16 IS discriminating
   (the D4 leak), and checks 4/10/11 pass vacuously on the old
   binary unless bundled with a scope-positive control, which
   the gate does. Final sets — discriminating {1–14, 16},
   nondiscriminating [15, 17, 18] — reproduced by the parent
   negctl (0/15, all 15 named).
4. **Builder battery interruption (first default run exit 101,
   log overwritten):** detail lost, and that is a builder-log
   evidence loss, not a parent issue. The parent battery ran
   clean end-to-end (default 1918/0, nodefault 1918/0), so no
   adjudication by isolated rerun was needed. The driver
   follow-up (preserve interrupted-run logs on resume) is
   recorded in §6.
5. **M169 invariant holds:** the `import.meta.resolve`
   closure captures only `Option<String>` and
   `Option<ImportMap>` (plain data) — `loader.rs:476` comment
   records it; no `JsObject` is captured in a native closure
   in the new code. `import_map.rs` carries no Boa values at all.
6. **M136 assert reversal** (scopes-only map valid) is in the
   code with an explanatory comment (`import_map.rs:499`) and a
   dedicated test (`:744`); the old assertion was updated, not
   silently deleted.

Follow-ups carried (§6): multiple import maps merging, URL-like
keys + URL-like specifier remapping, `"integrity"` member,
0-arg `import.meta.resolve()` arity message (M135 §5.4),
M132 §7.7 results-doc re-baseline, battery-resume log
overwrite. Worker import maps stay a deliberate spec non-gap.

M173 is DONE and verified. Chain item 17 of 25 complete.
