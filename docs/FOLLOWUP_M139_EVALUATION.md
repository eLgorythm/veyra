# FOLLOW-UP M139 EVALUATION — CORS Tier 1 cheap follow-ups (6 items)

## §0. Summary

M139 is the 6-item cheap follow-up bundle El picked on 2026-11-24
16:54 WIB ("Oke follow up cors 1 dulu") — option C, before CORS
Tier 2 and before the credentials channel (both deferred, not
cancelled). All six items are done:

1. **Preflight `Allow-Origin` check** (M138 §7.4): `cors_check`
   now also runs on the preflight response.
2. **Null-prefix import map block** (M136 §7): the longest matching
   prefix wins across ALL values; a null longest match blocks.
3. **`import.meta.resolve()` 0-arg** (M135 §5.4) — **plan
   CORRECTED before any fixed-tree run**: the WebIDL arity premise
   is wrong (verified against the live HTML Standard); 0-arg
   already converts like `undefined`, spec-correct. No engine
   change; closed by pinning the behavior in tests.
4. **Pin (0,0) M131** — audited first with probes on the
   unmodified tree: one REAL bug found and fixed (dynamic import of
   a module throwing `new Error` dropped its position), the rest
   pinned honestly.
5. **`outerHTML` setter** (main realm) + **`XMLSerializer` in
   worker scope** (M129 follow-ups).
6. **`navigator.userAgentData`** (M134 follow-up, main realm only).

Gates 12/12 both drivers (BiDi needed one re-run: the transient
worker-listing flake, third occurrence — see §5.5). Negative
control 5/12 both — checks 4, 5, 6, 8, 10 are controls/pins by
design (gate corrections §4.1, M112 precedent). jscompat 76 → **78
/ 0 / 0** both drivers. Engine tests +17 (13 in `veyra-js --lib`,
4 in `veyra-engine-api`).

## §1. Problem and evidence

### §1.1 The audit (done before any engine change)

**Item 4 audit — probes on the UNMODIFIED tree**
(`m131-audit-probe-bidi.mjs`, `m131-audit-probe2-bidi.mjs`,
`m131-audit-probe-cdp.mjs`; logs `m131-audit-probe.log`,
`m131-audit-probe2.log`, `m131-audit-probe-cdp.log`):

- Page `<script>` syntax error (`const x = ;` on script line 3):
  CDP `Runtime.exceptionThrown` fires with REAL position (2,10)
  0-based = script line 3, col 11 — `JsError` fields populated via
  shape (3) `at line 3, col 11 (native)`. BiDi log event text
  carries the position inline in Boa's message. **No fix needed —
  pin it.**
- Static page module throwing `new Error`: CDP exceptionThrown
  (1,6) — REAL position; `run_module`'s `.stack` extraction works.
  **No fix needed — pin it.**
- Static page module throwing a primitive: (0,0) — honest (no
  `.stack`). **Pin it.**
- **Dynamic `import()` of a module throwing `new Error`:
  exceptionDetails (0,0) — REAL BUG, position dropped.** The
  reason's `.stack` EXISTS and is parseable (probe 2:
  `at <main> (http://…/err.mjs:1:7)`; deep throw first frame
  (1,22)). Root cause: `settle_if_done` (`runtime.rs:2427`) and
  `parse_link_module` (`:3293`) build `JsError::new(message)` with
  NO position; only `run_module` (`:3340`) extracts from `.stack`.
  **Fixed: shared `reason_position` helper used at all 3
  rejection sites.**
- Dynamic import of a primitive: (0,0) — honest (no `.stack`).
  **Pin it.**
- `errors_to_log_events` uses `err.message` verbatim — Veyra adds
  no position substring; `(script:0:2:7)` in throw logs comes from
  Boa's message itself.
- **Gate consequences (M112-style):** check 7 = dynamic-import
  module-Error → (0,6) [the fix; must FAIL on old tree]. Check 8 =
  module-primitive (0,0) pin + page parse-error position (BiDi log
  text contains `at line 3, col 11`; CDP exceptionThrown (2,10)) —
  a PIN check that PASSES on the old tree by design; recorded as a
  pin, not a gate failure.

**Item 3 — live-spec verification (before any fixed-tree run).**
The plan's §1.3/§2.3 asserted a WebIDL arity TypeError
(`"1 argument required, but only 0 present"`) for 0-arg
`import.meta.resolve()`. Verified against the live HTML Standard
(crawled 2026-11-24 10:00 UTC, §8.1.6.7.1
HostGetImportMetaProperties): `resolve` is built via
`CreateBuiltinFunction(steps, 1, "resolve", « »)` — there is NO
`ImportMeta` WebIDL interface, and the steps do
`ToString(specifier)` FIRST. Chromium evidence (nodejs/node#49516,
quoting Chromium verbatim):
`TypeError: Failed to execute 'resolve' on 'import.meta': Failed to
resolve module specifier …` — a builtin-call wrapper around the
resolution failure, never an arity message. So: NO arity error;
0-arg already converts like `undefined` (spec-correct); NO engine
change for item 3; closed by pinning the behavior in tests. NO
Chrome-prefix wrapper either — M135/M136 tests assert exact
messages (`TypeError:bare specifier blocked by import map:
blocked`, `TypeError:bare specifier not supported (no import maps):
lodash`) and the wrapper would break them.

**Items 1, 2, 5, 6 — audit notes.** Item 1: `validate_preflight_response`
(`cors.rs:272`) checked status + Allow-Methods + Allow-Headers but
never ran `cors_check` on the preflight response (M138 §7.4).
Item 2: `ImportMap::lookup` skipped null values when searching for
the best prefix, so a null prefix never blocked (M136 §7). Item 5:
`outerHTML` was getter-only (M129); `XMLSerializer` was main-realm
only (M129). Item 6: `navigator.userAgentData` absent (M134).

### §1.2 What the probes proved about driver visibility

Two live probes (old tree, `probe-check7-bidi.log`,
`probe-check8-bidi.log`, `probe-check8-cdp.log`) established the
gate channels:

- Puppeteer's evaluate error for a throwing dynamic import is an
  EMPTY message with stack `"Uncaught"` — the numeric
  `exceptionDetails` are invisible to the driver. `pageerror`
  carries only the message. **Numeric line/column assertions
  therefore REQUIRE a raw protocol section inside the gate** (see
  §4.1).
- Puppeteer `pageerror` DOES surface a page parse error's message
  with `at line 3, col 11` inline; Playwright `pageerror` surfaces
  the same position string (message stripped of the `SyntaxError: `
  prefix, stack empty). **The page parse-error pin uses the driver
  `pageerror` channel.**
- Playwright `context.newCDPSession` is NOT available:
  `Target.attachToBrowserTarget: Method not found` (known gap,
  M120 §6 follow-up). The CDP raw section therefore connects a raw
  WebSocket to the page target's `webSocketDebuggerUrl` from
  `/json/list` (the raw-exception-line-col pattern).

## §2. Design

### §2.1 What shipped

**Item 1 — preflight `Allow-Origin` check** (`cors.rs`,
`bindings.rs:5173`): `validate_preflight_response` gains `origin:
&str` as its first parameter and runs
`cors_check(origin, credentials_include, headers)` after the
method/header checks; failure is wrapped as
`CORS preflight failed: <cors_check message>`. Only successful
preflights are cached (unchanged). The call site in
`bindings.rs:5173` passes `&origin`.

**Item 2 — null-prefix import map block** (`import_map.rs`
`lookup`): the best prefix is now tracked over ALL values (null or
URL) by key length; best Blocked → `Err("bare specifier blocked by
import map: {spec}")`; best Url → resolve. Exact-key null still
blocks (unchanged).

**Item 3 — resolve() arity** (`loader.rs`): comment-only change
documenting the spec correction (§1.1). The Err arm keeps the
resolver's message verbatim. No behavior change.

**Item 4 — pin (0,0) / fix the dropped position**
(`runtime.rs`): shared `reason_position(&mut self, reason:
&BoaValue)` helper — extracts (line, column) from the reason's
`.stack` first frame, exactly the extraction `run_module` already
did inline; used at all three rejection sites (`settle_if_done`,
`parse_link_module`, `run_module` — the inline extraction in
`run_module` is replaced by the helper call). No position is ever
fabricated: a reason without a parseable `.stack` still yields
(None, None) → (0,0).

**Item 5a — `outerHTML` setter** (`bindings.rs`): setter on the
Node prototype — `parse_fragment` with the PARENT's tag as context;
no parent → no-op; parent is Document →
`throw_named("NoModificationAllowedError", …)`; the fragment's
children are inserted before the node via `insert_before`, then
the node is removed via `remove_child`; ONE ChildList mutation
record on the parent (added = fragment children, removed = node),
prev/next siblings captured before the change.

**Item 5b — `XMLSerializer` in worker scope**
(`worker_bindings.rs`, `bindings.rs`): `build_xml_serializer_proto`
made `pub(crate)`; `install_worker_globals` builds the proto,
stores `__xml_serializer_proto` in refs, and installs the
constructor as the global `XMLSerializer`. Worker has NO DOM —
`serializeToString` can only see non-nodes and throws TypeError via
`arg_node`; real node serialization in workers needs DOM in
workers (separate milestone, NOT this one). **Fix found by the
engine test**: the constructor had no `.prototype` link, so `new
XMLSerializer() instanceof XMLSerializer` threw
(`function has non-object prototype in instanceof check`);
`build_xml_serializer_constructor` now links
`ctor.prototype` ↔ proto (the Event-constructor pattern) in both
realms.

**Item 6 — `navigator.userAgentData`** (`bindings.rs`): `build_user_agent_data`
+ `ua_data_platform()` / `ua_data_architecture()` /
`ua_data_bitness()` derived from host consts (M134 pattern —
`"Linux"`/`"macOS"`/`"Windows"`, `"x86"`/`"arm"`, pointer width);
fresh object per access via a `get userAgentData` getter in
`build_navigator`; `brands: [{brand: "Veyra", version: "0"}]`,
`mobile: false`, `platform` derived; `getHighEntropyValues(hints)`
returns a deferred promise resolved with a UADataValues dict
(low-entropy brands/mobile/platform always + requested known hints:
platform, platformVersion `""`, architecture, model `""`,
uaFullVersion `"0.1"`, bitness); 0-arg → WebIDL arity TypeError
(`NavigatorUAData` IS a real WebIDL interface — unlike
`import.meta.resolve`); non-object → TypeError; hints read
array-like (length + indexed gets), length capped at 64; unknown
hints (`formFactors`, `wow64`, …) ignored (follow-up).

### §2.2 What M139 must NOT touch (verified untouched)

M79, Bab IV, credentials channel, CORS Tier 2, DOM in workers,
`navigator` in workers — all out of scope (§5). XHR untouched
(`"cross-origin request not supported"` still in
`xhr_bindings.rs`); the loader's `same_origin` gate untouched;
no old regression test changed or deleted.

## §3. Implementation

### §3.1 Files changed

- `crates/veyra-js/src/cors.rs` — `validate_preflight_response`
  gains `origin` + the `cors_check` call (item 1).
- `crates/veyra-js/src/import_map.rs` — `lookup` tracks the best
  prefix over null + URL values (item 2).
- `crates/veyra-js/src/loader.rs` — comment-only spec correction
  (item 3).
- `crates/veyra-js/src/runtime.rs` — `reason_position` helper +
  3 call sites (item 4); 3 outerHTML setter engine tests (item
  5a); 2 resolve pin tests (item 3); 3 item-4 engine tests.
- `crates/veyra-js/src/bindings.rs` — `outerHTML` setter (item
  5a); `build_xml_serializer_constructor` prototype link (item 5b);
  `build_user_agent_data` + navigator getter (item 6).
- `crates/veyra-js/src/worker_bindings.rs` — `XMLSerializer` in
  worker globals (item 5b).
- `crates/veyra-engine-api/tests/worker_realms.rs` — 1 worker
  XMLSerializer test (item 5b).
- `crates/veyra-engine-api/tests/navigator_user_agent_platform.rs`
  — 3 userAgentData tests (item 6).
- `tests/jscompat-fixtures/browser-apis.html` — `navigator-ua` +
  `outerhtml-set` markers.
- `crates/veyra-bidi/tests/client/jscompat-bidi.mjs`,
  `crates/veyra-devtools/tests/client/jscompat-cdp.mjs` — 2 new
  (F) checks each.
- `crates/veyra-bidi/tests/client/puppeteer-followup-m139-bidi.mjs`,
  `crates/veyra-devtools/tests/client/playwright-followup-m139.mjs`
  — new 12-check gates.
- `docs/TEST_CAPABILITY_MATRIX.md` — Import maps row (M139
  null-prefix note + M139 gates), DOM serialization row
  (outerHTML setter), Worker row (worker XMLSerializer), CORS row
  (preflight ACAO check), NEW `navigator.userAgentData` row in §5
  (no navigator row existed before M139).
- `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` — 2 new rows in
  place (§C outerHTML setter, §F userAgentData). Headline + §J stay
  the 2026-11-22 snapshot (re-baseline still open).

### §3.2 Engine tests (17 new — exact count)

`veyra-js --lib` (+13):
- `cors::tests` (+3): `preflight_without_allow_origin_rejected`,
  `preflight_wildcard_origin_rejected_with_include`,
  `preflight_matching_origin_with_include_allowed`.
- `import_map::tests` (+2): `null_prefix_blocks_when_longest_match`,
  `longer_url_prefix_beats_shorter_null_prefix`.
- `runtime::tests` resolve pins (+2):
  `module_resolve_zero_args_converts_like_undefined`,
  `module_resolve_explicit_undefined_matches_zero_args`.
- `runtime::tests` item 4 (+3): `eval_syntax_error_reports_real_position`,
  `awaited_rejection_with_error_reason_reports_position`,
  `module_primitive_reason_reports_no_position`.
- `runtime::tests` outerHTML (+3):
  `outer_html_setter_replaces_node`,
  `outer_html_setter_on_parentless_node_is_noop`,
  `outer_html_setter_on_document_child_throws`.

`veyra-engine-api` (+4):
- `navigator_user_agent_platform` (+3):
  `user_agent_data_low_entropy_values`,
  `user_agent_data_high_entropy_values`,
  `user_agent_data_get_high_entropy_values_requires_hints`.
- `worker_realms` (+1):
  `worker_xml_serializer_present_but_cannot_serialize_nodes`.

All 17 pass (see §6). No engine test reworked; no old test touched.

### §3.3 Fixture + jscompat

`browser-apis.html` gained the `navigator-ua` and `outerhtml-set`
markers; both jscompat scripts gained 2 new (F) checks:
`navigator.userAgentData low-entropy values` and
`outerHTML setter replaces the node`. jscompat **76 → 78 / 0 / 0**
both drivers (see §6).

## §4. Gates

Two new 12-check gate scripts (see §3.1). Both are HYBRID by
design: checks 1–6, 9–12 run through the driver; checks 7/8 read
NUMERIC `exceptionDetails` through a RAW protocol section in the
same script (§1.2 — no driver exposes the numbers).

### §4.1 Gate corrections (M112 precedent — BEFORE the fixed-tree run)

The plan's §4 as written could not stand; three corrections,
decided from the audit + protocol evidence before any fixed-tree
run:

1. **Check 5 (arity message) → pin.** The plan asserted a WebIDL
   arity TypeError. The live HTML Standard proves there is no
   arity error (§1.1). Check 5 now asserts: 0-arg → TypeError
   naming `"undefined"`, no arity wording. It PASSES on the old
   tree by design.
2. **Check 4 → control.** The plan's negctl text claimed check 4
   fails on the old tree ("cek 4 resolve juga — gagal dengan alasan
   berbeda"). Wrong: on the old tree the null prefix is skipped, so
   `app/lib/util.js` already resolves through the longer URL
   prefix. Check 4 passes on the old tree by design — it pins that
   the fix does not over-block. (Same class of error as the M138
   check-4/8 counting correction: the engine was right, the gate
   counted wrong.)
3. **Check 8 is ONE check, not two.** The first gate draft recorded
   the parse half and the primitive half as two separate `check()`
   calls (13 results). Merged into a single check-8 verdict (parse
   position AND primitive (0,0)) before the negctl re-run.

**Expected negative control (corrected): 5/12 pass** — checks 4, 5,
6, 8, 10 (controls/pins by design); checks 1, 2, 3, 7, 9, 11, 12
fail on the old behavior. The plan's "0/12" is superseded by this
correction (the plan itself already named 6 and 10 as controls).

### §4.2 Negative control: 5/12 both (as corrected)

BiDi (`gate-bidi-negctl.log`) and CDP (`gate-cdp-negctl.log`),
both against the M138 binaries (built 2026-11-24 06:30/06:33 UTC,
untouched by M139 edits). Passing checks, identical on both
drivers: 4, 5, 6, 8, 10. Every failing check failed for the
recorded old-tree reason (log read in full):

- 1: preflight without ACAO — fetch RESOLVED (`"resolved
  unexpectedly"`).
- 2: preflight ACAO `*` + include — rejected with the MAIN-response
  message `CORS check failed: Access-Control-Allow-Origin "*" does
  not match origin …` (not `CORS preflight failed`).
- 3: null prefix — `bare specifier not in import map:
  app/blocked.js` (not `blocked by import map`).
- 7: dynamic import module-Error — exceptionDetails (0, 0)
  result + event (the dropped-position bug).
- 9: outerHTML setter — `xGone: false`, parent innerHTML
  unchanged.
- 11: worker `XMLSerializer` — `typeof` is `"undefined"`,
  construction throws ReferenceError.
- 12: `userAgentData` — evaluate throws (BiDi: empty error; CDP:
  `TypeError: cannot convert 'null' or 'undefined' to object`).

Pin evidence in the negctl logs: check 5's old-tree message is
`bare specifier not in import map: undefined` — names
`"undefined"`, no arity wording; check 8's parse half already
carries `at line 3, col 11`.

### §4.3 Fixed-tree gate: 12/12 both

- BiDi (`gate-bidi-fixed-rerun.log`): **12/12**. First fixed-tree
  run was 11/12 — check 11 failed on the transient worker-listing
  flake (`no worker listed after 10s (workers=0)`); re-run 12/12
  (see §5.5).
- CDP (`gate-cdp-fixed.log`): **12/12** first try.
- Check 7 on the fixed tree: (0, 6) result + event (CDP), (0, 6)
  (BiDi) — the fix, discriminated exactly where the old tree gave
  (0, 0).

## §5. Deviations

### §5.1 `import.meta.resolve()` arity (plan correction, §1.1)

The plan's §1.3/§2.3/§4-check-5 asserted a WebIDL arity TypeError.
Live-spec verification proved the premise wrong before any
fixed-tree run. No engine change; behavior pinned in tests + gate
check 5. The M135 §5.4 follow-up is CLOSED by this correction
(the follow-up's premise, not just its implementation).

### §5.2 Check 4 is a control, check 8 is a pin (gate corrections §4.1)

Recorded in §4.1. The plan's "0/12" negctl expectation is
superseded: corrected expectation 5/12, met exactly on both
drivers.

### §5.3 Worker `XMLSerializer` cannot serialize nodes (by design)

No DOM in workers. `serializeToString` throws TypeError on any
argument a worker can pass (non-nodes only). Real node
serialization in workers needs DOM in workers — separate
milestone, NOT this one. The constructor's `.prototype` link was
missing and is now set (Event pattern); without it `instanceof`
threw.

### §5.4 `getHighEntropyValues` unknown hints ignored (follow-up)

`formFactors`, `wow64`, and other newer hints are ignored (no key
appears). Follow-up, not built.

### §5.5 Worker-listing flake — THIRD occurrence (follow-up triggered)

The first fixed-tree BiDi gate run failed check 11 with `no worker
listed after 10s (workers=0)`; the re-run passed 12/12. This is
the THIRD occurrence of the worker-realms listing flake (M129
parent regressions + M133 parent raw + M139 builder gate). Per the
standing M129 note, the third occurrence triggers the follow-up
look at the 5 s poll / `realmCreated` delivery under load. That
look is NOT this milestone's scope; it is recorded here as a
follow-up. (Note: this gate polls 10 s, not 5 s — the listing
still had not arrived.)

### §5.6 Still open (NOT this milestone)

Credentials channel to the client (M138 §7.4 — sharpest
follow-up), CORS Tier 2 (module loader), CORS Tier 3 (XHR +
opaque), same-origin `Origin` sending, `getHighEntropyValues`
newer hints (§5.4), DOM in workers (§5.3), worker-listing flake
look (§5.5), import-map `"scopes"` (M136 Tier 2), worker import
maps (M136 §5.5), sibling family `lastElementChild` /
`nextElementSibling` / `previousElementSibling` (M133).

## §6. Tallies (builder)

Builds (own runs): debug exit 0 (39.01 s), release exit 0
(2 m 44 s); 3 warnings, all pre-existing (`let mut shared`
unused-mut at `bindings.rs:920`, `:941`, `observer.rs:215`) — none
in M139-edited regions, count unchanged from M137/M138.

- Engine tests: `veyra-js --lib` 219 passed, 0 failed (13 new by
  name); `navigator_user_agent_platform` 9/9 (3 new);
  `worker_realms` 7/7 (1 new). **+17 new engine tests total.**
- Gates: BiDi **12/12**, CDP **12/12**; negative control **5/12**
  both (corrected expectation, §4.1/§4.2).
- Battery **1659 / 1679 / 1659 / 65 CLEAN as-run** (delta exactly
  +17 / +17 / +17 / +2 vs M138 — the +2 stub delta is the two pure
  `import_map` unit tests, the only new tests in the
  non-`js`-feature subset), TND **73/47** (failed-name SET
  diff-verified IDENTICAL to M138), fuzz **2000/2000** (slowest
  10,360 µs #0), M11 ✓✓, cross-check **5135/47** (M138: 5082/47;
  delta +53 = 17+17+17+2+0). Durations: default 13 m 29 s
  (includes ~7 min blocked on the package-cache lock held by
  another chat's `cargo build -p veyra-cli` — the battery waited,
  nothing was killed), realtext 12 m 44 s, nodefault 11 m 47 s,
  stub 8 s, TND 31 s, fuzz + M11 ~2 s; total ~38 m 41 s.
- Regressions **170/170** (168 + the 2 new M139 gates, both 12/12
  inside the run). M138 gates still 8/8 both; M136 gates still 8/8
  both. Wikipedia gate passed as-run (goto 9,019 ms, bodyChars
  146,806).
- Raw **16/16 effective** (15/16 as-run: `raw-worker-realms-bidi`
  failed on `(realm-destroyed) destroyedSeen=false stillListed=false`
  — the `realmDestroyed` event did not arrive in the gate's wait;
  isolated re-run PASSES (`destroyedSeen=true`), transient
  event-delivery timing, same family as the §5.5 flake).
- Gate 3 **23/23** (re-run from scratch: VM/service restart #46
  cut attempt 1 at 13/23, all PASS; nothing tallied from the
  partial run).
- Probes **11/11 both** (both `firstFailure` spellings count 11
  in both logs). Old probe **3/3 effective** (2/3 as-run:
  Wikipedia DEBUG 10 s goto-timeout flake → proof: release binary
  + 30 s cap, goto 11,913 ms, screenshot 23,673 B, textContent
  146,806, innerText 109,530 — baseline-matching).
- jscompat **78/0/0 both** (76 → 78: the two new (F) checks —
  userAgentData + outerHTML setter — both PASS on both drivers).

M138 gates keep passing unchanged, as required (their preflight
responses already send ACAO `*`).

## §7. Parent verification

Parent logs: `~/workspace/m139-logs-v/` (builds, engine tests,
own gate runs, battery, regressions, raw, Gate 3, probes, old
probe + proof, jscompat, TND set diff). All numbers below are
the parent's own runs unless marked "builder".

### §7.1 Builds

- Debug exit 0 (4.77 s, incremental), release exit 0 (1.87 s,
  incremental). 3 warnings, all pre-existing `let mut shared`
  unused-mut at `bindings.rs:920`, `:941`, `observer.rs:215` —
  none in M139-edited regions, count unchanged from M137/M138.
  (Builder's full builds: debug 39.01 s, release 2 m 44 s.)

### §7.2 Engine tests (own runs, by name)

- `veyra-js --lib`: **219 passed, 0 failed** — all 13 new
  lib tests by name: 3 `cors::tests` (preflight), 2
  `import_map::tests` (null prefix), 2 `runtime::tests`
  resolve pins, 3 `runtime::tests` item-4, 3
  `runtime::tests` outerHTML.
- `veyra-engine-api --test navigator_user_agent_platform
  --test worker_realms`: navigator **9/9**, worker_realms
  **7/7** — all 4 new tests by name (3 userAgentData, 1
  worker XMLSerializer). **17/17 new tests pass.**

### §7.3 Code reads

- `cors.rs` `validate_preflight_response`: new first param
  `origin: &str`; after the method/header checks it runs
  `cors_check(origin, credentials_include, response_headers)`
  and wraps failure as `CORS preflight failed: <check message>`.
  Only successful preflights are cached (unchanged).
- `import_map.rs` `lookup`: exact-key match unchanged; the
  prefix loop now tracks the best (longest-key) match over
  ALL values — best Blocked → `Err("bare specifier blocked
  by import map: …")`, best Url → resolve. Exactly the plan.
- `runtime.rs` `reason_position` (:3342–3353): reads the
  reason's `.stack` via `parse_boa_error_position`; non-object
  or unparseable → `(None, None)` — never fabricates. Called
  at all 3 rejection sites (:2438 `settle_if_done`, :3307
  `parse_link_module`, :3388 `run_module`).
- `bindings.rs` outerHTML setter (:1971–2011): no parent →
  no-op; parent Document → `NoModificationAllowedError`;
  parent's tag as fragment context; children inserted before
  the node, node removed, ONE ChildList record (added =
  fragment children, removed = node, prev/next captured
  before). `build_xml_serializer_constructor`: links
  `ctor.prototype` ↔ proto (Event pattern) — the constructor
  previously had no `.prototype`, so `instanceof` threw.
  `build_user_agent_data` (:7304+): brands `[{Veyra, 0}]`,
  `mobile: false`, platform/architecture/bitness from host
  consts; `getHighEntropyValues` 0-arg → WebIDL arity
  TypeError (`NavigatorUAData` IS a real WebIDL interface),
  non-object → sequence TypeError, array-like read capped
  at 64, unknown hints ignored.
- `worker_bindings.rs` (:956–975): proto built via
  `build_xml_serializer_proto`, stored as
  `__xml_serializer_proto`, constructor installed as global
  `XMLSerializer`.
- `loader.rs`: comment-only spec correction, no behavior
  change — verified by reading the resolve closure.

### §7.4 Item 3 — the plan premise was wrong (parent's error, owned)

The parent verified the builder's correction against the
**live HTML Standard §8.1.6.7.1 HostGetImportMetaProperties**
(`html.spec.whatwg.org/multipage/webappapis.html`, lines
4342–4356, crawled 2026-11-24 11:37 UTC): the steps do
`ToString(specifier)` FIRST; `resolveFunction` is built via
`CreateBuiltinFunction(steps, 1, "resolve", « »)`; there is
NO `ImportMeta` WebIDL interface and NO arity error.
`CreateBuiltinFunction`'s `1` is the function's `length`,
not an arity enforcement. The M139 plan's §1.3/§2.3 premise
(a WebIDL arity message) was the parent's error, and the
M135 §5.4 follow-up is closed by this correction — the
follow-up's premise, not just its implementation. Chromium
evidence (nodejs/node#49516, quoting Chromium verbatim)
confirms the shape: `TypeError: Failed to execute 'resolve'
on 'import.meta': Failed to resolve module specifier …` — a
builtin-call wrapper around the resolution failure, never an
arity message. NO engine change and NO Chrome-prefix wrapper
either (M135/M136 tests pin the exact resolver message) —
that leaves Veyra's message shape deviating from Chrome's
exact wording, recorded here as an accepted deviation.

### §7.5 Negative control — read in full, adjudicated legitimate

**5/12 both**, passing set {4, 5, 6, 8, 10} identical on
both drivers. Failures for the recorded old-tree reasons:
check 1 = preflight without ACAO, fetch `"resolved
unexpectedly"`; check 2 = preflight ACAO `*` + include
rejected with the MAIN-response message (`CORS check failed:
Access-Control-Allow-Origin "*" does not match origin …`,
not `CORS preflight failed`); check 3 = `bare specifier not
in import map: app/blocked.js`; check 7 = dynamic-import
module-Error exceptionDetails (0,0) (BiDi raw (0,0); CDP
result (0,0) + event (0,0)); check 9 = `xGone: false`,
parent innerHTML unchanged; check 11 = worker `typeof
XMLSerializer` `"undefined"`, ReferenceError; check 12 =
userAgentData evaluate throws (BiDi empty error; CDP
`TypeError: cannot convert 'null' or 'undefined' to
object`). Pin evidence: check 5's old-tree message is `bare
specifier not in import map: undefined` (names
`"undefined"`, no arity wording); check 8's parse half
already carries `at line 3, col 11`. The §4.1 gate
corrections (check 5 → pin, check 4 → control, check 8
merged to one verdict) are legitimate under the M112
precedent — decided before the fixed-tree run, from the
§2.4 audit + protocol evidence.

### §7.6 Gates (own runs)

- **BiDi 12/12, CDP 12/12.** Check 7 passes **(0, 6)** on
  both drivers (vs (0,0) on the old tree — the fix
  discriminated exactly). The BiDi gate script was read end
  to end (442 lines): fixture import map `{ 'app/': null,
  'app/lib/': '<xOrigin>/lib/' }` is the discriminating
  pair (check 3 blocks `app/blocked.js` via the null prefix,
  check 4 resolves `app/lib/util.js` via the longer URL
  prefix); the raw section follows the raw-exception-line-col
  pattern (second WS, fresh tab, `script.evaluate` +
  awaitPromise). The CDP gate's check 7/8 assertions were
  read: both result AND event must be (0,6) / (0,0).

### §7.7 Item-4 audit evidence (own read of the builder's probes)

- Probe 2 (old tree, dynamic import): the module-Error
  reason's `.stack` IS parseable — `at <main>
  (…/err.mjs:1:7)` and the deep throw's first frame `(1,22)`
  — so the position was available and was dropped by
  `settle_if_done` / `parse_link_module`. The bug was real;
  the fix (shared helper at all 3 sites) addresses exactly
  the dropping sites.
- Probe 1 (BiDi, old tree): page-parse log events carry
  `SyntaxError: … at line 3, col 11 (native)`; eval-SyntaxError
  exceptionDetails (0,4) — real position.
- CDP audit probe (old tree): page-parse exceptionThrown
  (2,10); static page module throwing `new Error` (1,6) —
  `run_module`'s `.stack` extraction works on the static
  path; static module primitive (0,0) — honest.

### §7.8 Battery (own runs, drivers copied from m138-logs-v, L= updated in all four, diff = ONLY the L= line)

- default **1659/0** (6 m 03 s), realtext **1679/0**,
  nodefault **1659/0**, stub **65/0** (delta +2 vs M138's 63
  — the two pure `import_map` unit tests, the only new tests
  in the non-`js`-feature subset), TND **73/47** (failed-name
  SET diff-verified IDENTICAL to M138, 47 names), fuzz
  **2000/2000** (slowest 15,074 µs #0), M11 style +
  geometry hash tests ok, cross-check **5135/47**. All
  match the builder's numbers exactly. Total wall time
  11:39:29 → 11:57:59 UTC (~18.5 min; the builder's run took
  ~38 min including ~7 min blocked on another chat's
  package-cache lock).

### §7.9 Regressions, raw, Gate 3 (own runs)

- Regressions **170/170 effective**: 169/170 as-run; the
  only failure is `playwright-wikipedia.mjs` — the known
  DEBUG 10 s goto flake (`page.goto: Timeout 10000ms
  exceeded`). Proof (copy in the client dir, `10_000` →
  `30_000`, diff-verified to be ONLY the timeout changes,
  release binary via `VEYRA_BIN`, copy deleted after):
  exit 0, goto 12,658 ms, title "Internet - Wikipedia",
  bodyChars 146,795 — baseline-matching.
- Raw **16/16 as-run** — including `raw-worker-realms-bidi`,
  which passed as-run this time (no realmDestroyed
  transient).
- Gate 3 **23/23**.

### §7.10 Probes and jscompat (own runs)

- Modern probes **11/11 both** (BiDi exit 0, ~176 s; CDP
  exit 0, ~182 s). Known pre-existing pageErrors only:
  react.dev / nextjs.org `ReferenceError: self is not
  defined` (the recorded `window.self` follow-up) — no step
  fails on any site.
- Old probe **3/3 effective**: 2/3 as-run (Wikipedia DEBUG
  10 s goto flake again); proof (release + 30 s) exit 0,
  Wikipedia firstFailure null, goto 12,967 ms.
- jscompat **78/0/0 both** (76 → 78: the two new (F)
  checks — `navigator.userAgentData low-entropy values` and
  `outerHTML setter replaces the node`).

### §7.11 Follow-ups

- **Worker-listing flake — third occurrence confirmed**
  (M129 parent regressions, M133 parent raw, M139 builder's
  first fixed-tree BiDi gate run: `no worker listed after
  10s (workers=0)` despite the gate polling 10 s). Per the
  standing M129 note, the third occurrence TRIGGERS the
  follow-up look at the poll / `realmCreated` delivery under
  load. Not M139 scope; offered to El as a next choice.
  Related transient in the same run family
  (`raw-worker-realms-bidi` `realmDestroyed` not arriving in
  the gate's wait; isolated re-run PASS) did NOT recur in
  the parent's raw run.
- The credentials channel (M138 §7.4) and CORS Tier 2
  remain deferred, not cancelled.

### §7.12 Verdict

**M139 DONE and independently verified.** All six items are
in, with the item-3 plan premise corrected on the record,
the negctl adjudicated legitimate, and every parent tally
matching the builder's exactly (battery 1659/1679/1659/65,
cross-check 5135/47, regressions 170/170 effective, raw
16/16, Gate 3 23/23, probes 11/11 both, old probe 3/3
effective, jscompat 78/0/0 both). The choice opens again:
CORS Tier 2, the credentials channel, or the worker-flake
investigation.

## §8. Logs

- `~/workspace/m139-logs/` — all logs below.
- `build-debug.log` / `build-release.log` — debug exit 0
  (39.01 s), release exit 0 (2 m 44 s); 3 warnings, all
  pre-existing (`let mut shared` unused-mut at `bindings.rs:920`,
  `:941`, `observer.rs:215`) — none in M139-edited regions, count
  unchanged from M137/M138.
- `test-veyra-js-lib.log` — `veyra-js --lib` 219 passed, 0 failed
  (13 new tests by name, all ok).
- `test-engine-api-m139.log` — navigator 9/9, worker_realms 7/7
  (first run: worker test failed on the missing `.prototype` link,
  fixed in `build_xml_serializer_constructor`, re-run green).
- `m131-audit-probe*.mjs` + `*.log` — item-4 audit probes (old
  tree).
- `m139-check7-probe-bidi.mjs` + `probe-check7-bidi.log` — driver
  visibility probe (evaluate error is empty / `"Uncaught"`).
- `m139-check8-probe-bidi.mjs` / `m139-check8-probe-cdp.mjs` +
  logs — pageerror position-string probes.
- `gate-bidi-negctl.log` / `gate-cdp-negctl.log` — negative control
  5/12 both (read in full; §4.2).
- `gate-bidi-fixed.log` — first fixed-tree BiDi run 11/12
  (worker-listing flake, §5.5); `gate-bidi-fixed-rerun.log` —
  12/12.
- `gate-cdp-fixed.log` — 12/12 first try.
- `jscompat-bidi.log` / `jscompat-cdp.log` — 78/0/0 both.
- `raw-worker-realms-isolated.log` — isolated re-run of the
  transient raw failure: PASS (`destroyedSeen=true`).
- `probe-bidi.log` / `probe-cdp.log` — modern probes 11/11 both.
- `probe-old.log` — 2/3 as-run (Wikipedia flake);
  `probe-old-proof.log` — 3/3 effective (release + 30 s).
- `tnd-failed-m139.txt` / `tnd-failed-m138.txt` — the TND
  failed-name SET diff (identical, 47 names).
- `run-battery.sh` / `run-regressions.sh` / `run-raw.sh` /
  `run-gate3.sh` — copied from `m138-logs-v`, `L=` updated in all
  four, diff shows ONLY the `L=` line.
