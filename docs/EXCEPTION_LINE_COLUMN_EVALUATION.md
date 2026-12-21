# M131 — EVALUATION: `exceptionDetails` line/column (0,0) → `JsError.line`/`column`

**Milestone:** M131 — M96 follow-up: `exceptionDetails` lineNumber/columnNumber report (0,0) on both drivers
**Status:** BUILT (El 2026-11-23 15:56 WIB: "Gas" on the parent's M96 recommendation — first pick after the M123–M130 chain closed)
**Plan:** `docs/M131_PLAN.md`
**Wrap-up numbers:** ED **§138**, ARCH **§3.134**
**Builder logs:** `~/workspace/m131-logs/`, parent `~/workspace/m131-logs-v/`
**Baselines (parent-verified M130, final):** battery 1574/1594/1574/52, TND 73/47, fuzz 2000/2000, cross-check 4867/47; regressions 152; raw 14/14, Gate 3 23/23, probes 11/11 both, old probe 3/3 as-run; jscompat 72/0/6 both paths.

## §0. Summary

M128 proved live that every throw reports `exceptionDetails`
lineNumber/columnNumber = (0,0) while the `description`
carries the position — in BOTH drivers. The cause was not
the engine: `JsError.line`/`column` have been populated
since M128 (`runtime.rs`, 1-based, frame-first via
`parse_boa_error_position`), but both protocol layers
ignored the fields and instead called their own DUPLICATED
`parse_boa_position(&err.message)` helper, which searches
for `" at:"` — a substring in NO observed Boa 0.22.0
message shape. M131 uses the fields
(`saturating_sub(1)`, `None` → 0 honestly) and deletes
both helpers. No engine behavior change (one comment-only
edit in `runtime.rs`), no `stackTrace`, no change to the
module-primitive (0,0) case — pinned in the gate. Two new
raw protocol gates (CDP + BiDi), 6 checks each; both 6/6
on the fixed tree, with the required live negative control
(CDP 1/6, BiDi 2/6 — see §4.3 for why the two numbers
differ). Battery tallies match M130 exactly (net test
count 0); regressions 152 → 154, raw 14 → 16.

## §1. Problem and evidence

- **CDP** `crates/veyra-devtools/src/protocol.rs:385`
  (pre-fix): `let (line, col) =
  parse_boa_position(&err.message).unwrap_or((0, 0));`
  inside `js_error_to_exception_details` (:382). The helper
  (:349) searched for `" at:"`, split on `:`, subtracted 1.
  Its own unit test (:466
  `boa_position_parses_and_is_zero_based`) asserted on the
  synthetic string `"Error: boom (unknown at:1:7)"` — a
  shape Boa 0.22.0 never emits.
- **BiDi** `crates/veyra-bidi/src/dispatch.rs:1255`
  (pre-fix): the identical line, identical duplicated
  helper (:1277). No unit tests for it in dispatch.rs.
- **The fields exist and are populated.**
  `JsError { message, filename, line: Option<u32>, column:
  Option<u32> }` (`crates/veyra-js/src/runtime.rs:138-145`);
  the struct doc says both are 1-based and "CDP converts
  to 0-based at the protocol layer (M96)".
  `boa_error_to_js` (:1540) populates them from
  `parse_boa_error_position` (:1494, frame-first, three
  shapes: first stack frame, first-line trailing position,
  `at line 1, col 7 (native)`); 8 call sites. The
  module-arm rejection path (:3317) populates from the
  reason's `.stack` when present; primitive reasons →
  (None, None) → honest (0,0) — the known M128 limitation,
  UNCHANGED by this milestone.
- **All four `js_error_to_exception_details` call sites get
  the fix for free** — they all take `&JsError` already:
  CDP `server.rs:1467` (the `Runtime.exceptionThrown`
  event, the M96 probe path), CDP `server.rs:3708`
  (`Runtime.evaluate`), `:3955`
  (`Runtime.callFunctionOn`), BiDi `dispatch.rs:1391`
  (`script.evaluate` / `callFunction`).
- **Live evidence (M96 probe, parent-read, `m128-logs/`):**
  throw-new-Error → (0,0) with `(1:39)` in the
  description; multiline throw → (0,0) with `(3:30)`;
  native TypeError → (0,0) with `(1:20)`. All three
  shapes carry positions the old helper cannot see.
- **No `JsError` reaches the helpers without populated
  fields but with a parseable message** (plan risk 1):
  the builder verified by reading the call sites — every
  Boa-origin error goes through `boa_error_to_js`
  (populated) or the module-rejection path
  (populated-or-None). No message parsing was re-added
  anywhere.

## §2. Design

### §2.1 Use the fields, delete both helpers

In BOTH `js_error_to_exception_details` functions:

```rust
let line = err.line.map_or(0, |l| l.saturating_sub(1));
let col = err.column.map_or(0, |c| c.saturating_sub(1));
```

- The fields are 1-based (struct doc); both protocols
  want 0-based → `saturating_sub(1)`, exactly what the
  old helper did.
- `None` → 0, honestly: host-constructed `JsError::new(...)`
  errors and module-throw primitive reasons have no
  position, and (0,0) is the honest report — NEVER
  fabricate.
- `parse_boa_position` deleted in BOTH files. Grep-verified
  after the change: zero code references remain anywhere
  in the workspace — only doc-comment history notes
  mentioning the deleted helper by name
  (`protocol.rs:367`, `dispatch.rs:1256`,
  `runtime.rs:1491`), which is intentional record, not
  live code.
- Stale comments updated: BiDi `dispatch.rs:1247-1253`
  doc now says the line/column come from
  `JsError.line`/`column`; `runtime.rs:1490` "left
  untouched here" note now points at M131.

### §2.2 Tests — replace, don't just delete (count discipline)

- protocol.rs `boa_position_parses_and_is_zero_based`:
  REPLACED by `exception_details_uses_the_js_error_fields`
  — a `JsError` with `line = Some(3), column = Some(5)`
  maps to lineNumber 2 / columnNumber 4, and a
  `JsError::new(...)` with no fields maps to (0,0).
  (`line`/`column` are `pub` fields; set directly.)
- protocol.rs `exception_details_carries_the_real_message`:
  REWRITTEN to set the fields on the error (`err.line =
  Some(3); err.column = Some(5);`) and keep asserting
  lineNumber 2 / columnNumber 4 — the old version asserted
  the message-parse behavior and would FAIL (0,0) after
  the fix.
- Net test count UNCHANGED (one replaced, one rewritten):
  protocol tests still 5. Battery tallies match M130
  exactly (§6) — see §6 for the numbers.
- No dispatch.rs unit tests existed for the helper —
  nothing deleted there, and no BiDi-side unit test was
  added (per the plan's preference — the raw gate is the
  BiDi proof).

### §2.3 Non-goals (all held)

- No engine behavior change (`veyra-js` touched only for
  a comment — see §3.3).
- No `stackTrace` (Veyra has none; the M96 plan forbids
  faking one).
- No change to the module-primitive (0,0) case — pinned
  in both gates (check 5).
- No change to `exception_url`, `exceptionId`, `text`, or
  `description`.
- No BiDi `message` handling change (the `let _ =
  &err.message;` note in dispatch.rs stays).

## §3. Implementation

1. **CDP `protocol.rs`**: `js_error_to_exception_details`
   now reads the fields; `parse_boa_position` deleted;
   `boa_position_parses_and_is_zero_based` replaced by
   `exception_details_uses_the_js_error_fields`;
   `exception_details_carries_the_real_message` rewritten;
   the fn doc comment now records the M131 change and why
   the old helper was broken.
2. **BiDi `dispatch.rs`**: same change in
   `js_error_to_exception_details`; `parse_boa_position`
   deleted; the fn doc comment (:1247-1253) updated to say
   the line/column come from `JsError.line`/`column`
   (1-based, 0-based at the wire), (0,0) when absent.
3. **`runtime.rs:1490` comment**: the "left untouched
   here" note now points at M131 (comment-only — no
   behavior change, no test-count change).
4. **Grep-verify**: zero code references to
   `parse_boa_position` remain (§2.1).
5. Gates (§4). Battery / regressions / raw / Gate 3 /
   probes / jscompat (§6).

## §4. Gates

Two NEW raw protocol scripts (protocol-level assertions —
the M96 probe tradition, no driver evaluate semantics in
the way), added as named runs to `run-raw.sh` AND to
`run-regressions.sh` (M98 precedent) → regressions
**152 → 154**, raw **14 → 16**.

### §4.1 Gate 1 — raw CDP `crates/veyra-devtools/tests/client/raw-exception-line-col-cdp.mjs`

Spawns `veyra devtools` (loopback fixture page that
throws), raw WebSocket CDP. Each of the 6 shapes is ONE
check asserting BOTH the evaluate-result
`exceptionDetails` AND the `Runtime.exceptionThrown`
event (both go through the same helper):

| # | Shape | Expected (0-based) |
|---|-------|--------------------|
| 1 | `throw new Error('boom-1')` | (0, 6) |
| 2 | Multiline throw on line 3 | (2, 6) |
| 3 | Native `TypeError` (`null.x`) | (0, 5) |
| 4 | Page-script throw (inline script, throw on script line 2) — event only | (1, 6) |
| 5 | Module throw of a primitive reason (dynamic `import()`) | (0, 0) PINNED |
| 6 | `SyntaxError` (`eval('{{{')`) | (0, 4) |

**Derivation (live, at build time — never hardcoded from
the M96 log).** The probe (`derive-probe-cdp.log`, fixed
tree) printed the actual Boa messages; expected numbers
come from the FIRST stack frame (frame-first, as
`parse_boa_error_position` does):

- C1: `Error: boom-1 (<devtools>:1:7)` +
  `at <main> (<devtools>:1:7)` → 1-based (1, 7) →
  **(0, 6)**. (The M96 probe showed `(1:39)`/`(1:16)`
  because its expression differed — its numbers do NOT
  apply to this gate's expressions.)
- C2: `Error: boom-3 (<devtools>:3:7)` + first frame
  `(3:7)` → **(2, 6)**.
- C3: `TypeError: cannot convert 'null' or 'undefined'
  to object (<devtools>:1:6)` + frame `(1:6)` →
  **(0, 5)**.
- C4: `Error: page-boom (script:0:2:7)` + frame
  `(script:0:2:7)` → script line 2 col 7 → **(1, 6)**.
  (The throw is the first statement after the newline
  following `<script>`; Boa reports the `new Error`
  call site, col 7 — consistent with C1, where col 7 is
  also `new`.)
- C5: description is just `prim-reason`, no position →
  **(0, 0)**, result AND event.
- C6: `SyntaxError: abrupt end (<devtools>:1:5)` + frame
  `(1:5)` → **(0, 4)**.

Every evaluate races a 10 s watchdog. **Result: 6/6,
exit 0** (`gate-cdp.log`).

### §4.2 Gate 2 — raw BiDi `crates/veyra-bidi/tests/client/raw-exception-line-col-bidi.mjs`

Same six shapes via raw BiDi WebSocket
(`script.evaluate` → `exceptionDetails.lineNumber` /
`columnNumber`); derivation probe
(`derive-probe-bidi.log`) confirms the numbers are
IDENTICAL to the CDP gate's, as both adapters read the
same `JsError` fields. Check 4 differs honestly: BiDi
has NO `exceptionDetails` on its event path — page-script
throws surface as `log.entryAdded` `type: "javascript"`
(`errors_to_log_events`), which carries only `text`.
The check asserts exactly one such event whose text
contains the throw message AND its position substring
`(script:0:2:7)`. **Result: 6/6, exit 0**
(`gate-bidi.log`).

### §4.3 Negative control (REQUIRED, run live on the unmodified tree)

Originals restored from `m131-logs/*-orig.rs`
(diff-verified identical), debug rebuilt, both gates run:

- **CDP: 1/6** (`gate-cdp-negctl.log`) — checks 1, 2, 3,
  4, 6 FAIL with exactly **(0,0)** in BOTH the result
  and the event, descriptions carrying the real positions
  (`(<devtools>:1:7)`, `(3:7)`, `(1:6)`,
  `(script:0:2:7)`, `(1:5)`); check 5 passes (pinned
  (0,0)). The gate sees the defect exactly as specified.
- **BiDi: 2/6** (`gate-bidi-negctl.log`) — checks 1, 2, 3,
  6 FAIL with exactly **(0,0)**; check 5 passes (pinned);
  **check 4 PASSES on the unmodified tree too — by
  design, and this is a plan-expectation correction, not
  a gate hole.** The plan said "(0,0 for checks 1–4, 6)"
  for BiDi, but BiDi's event path has no line/column
  fields at all: the `log.entryAdded` text ALWAYS carried
  the position substring (it is the raw Boa message), so
  check 4 is a presence/shape assertion that cannot
  discriminate between trees. The BiDi defect proof is
  checks 1–3 and 6 (the `exceptionDetails` fields) —
  which fail (0,0) on the unmodified tree exactly as
  required. Nothing was changed to make check 4 pass on
  either tree; it pins the event's existence and text
  shape.
- Fixed files restored byte-identical (parent-style
  diff against `m131-logs/*-fixed.rs`: identical) and
  both gates re-run **6/6** (`gate-cdp-restore.log`,
  `gate-bidi-restore.log`).

### §4.4 Plan corrections (all proven live, none silently assumed)

1. **SyntaxError shape.** The plan expected check 6 to
   surface via the `at line 1, col 7 (native)` shape
   (shape (3) of `parse_boa_error_position`). Live,
   `eval('{{{')` surfaces via the FIRST-FRAME shape
   `(1:5)` → (0, 4). A direct parse error (`{{{` as the
   expression) was probed too (`derive-probe-bidi.log`,
   C6b): it yields `SyntaxError: abrupt end (native)`
   with NO position at all, i.e. (0, 0) — so the native
   shape does not surface a position through
   `Runtime.evaluate` either. The gate uses
   `eval('{{{')` → (0, 4); the eval doc records the
   correction. (The `at line 1, col 7 (native)` shape
   from the M128 comment is a `veyra js-eval` shape, not
   a protocol-evaluate shape — not re-verified here.)
2. **BiDi check 4 negative control** — see §4.3: the
   plan's "(0,0 for checks 1–4, 6)" cannot apply to a
   check that asserts an event with no line/column
   fields. Corrected on the record, gate unchanged.
3. **Regression wiring.** The plan says "added as named
   runs to run-raw.sh". The 152 arithmetic proves the
   regression count comes from the globs (37 + 49 + 59 +
   3) + 4 named raw runs — scripts in run-raw.sh alone
   (M117/M120/M121) are NOT in the regression count. So
   both gates were added as named runs to
   run-regressions.sh too (M98 precedent), one per
   script, to reach the plan's stated 152 → 154. The
   CDP gate is the first raw CDP script in the
   regression count.

## §5. Deviations

1. **No engine behavior change — held.** The only
   `veyra-js` edit is the `runtime.rs:1490` comment
   (§3.3). The fields and the parser already existed
   (M128).
2. **No new BiDi unit test — held** (plan preference).
   The raw BiDi gate is the BiDi proof.
3. **§4.4 corrections 1–3** (SyntaxError shape, BiDi
   check-4 negative control, regression wiring) — all
   proven live and recorded above; no engine or gate
   behavior was bent to match the plan.
4. **No `JsError` without populated fields but with a
   parseable message was found** (plan risk 1) — no
   message parsing was re-added.

## §6. Tallies (builder)

- Builds: debug + release exit 0, 3 warnings each — all
  "variable does not need to be mutable", the pre-existing
  set (same as M130).
- Unit tests: `cargo test -p veyra-devtools --lib
  protocol` — 5 passed, 0 failed (replacement test
  `exception_details_uses_the_js_error_fields` +
  rewritten `exception_details_carries_the_real_message`
  both pass; count unchanged at 5).
- Gates: CDP **6/6** (exit 0), BiDi **6/6** (exit 0);
  negative control CDP **1/6**, BiDi **2/6** (see §4.3);
  restore re-run 6/6 both.
- Battery / regressions / raw / Gate 3 / probes /
  jscompat — builder's own runs:
  - **Battery (attempt 2, complete, BATTERY_EXIT=0).**
    Attempt 1 was killed by a VM restart 12 min into
    realtext (discarded per the no-partial-tally rule;
    attempt 2 re-run from scratch). Attempt 2:
    **default 1574/0, realtext 1593/1 as-run,
    nodefault 1574/0, stub 52/0, TND 73/47, fuzz
    2000/2000** (slowest 11,079 µs #0), **M11 ✓✓**
    (`m11_style_hashes_unchanged` + `m11_geometry_hashes_
    unchanged`), **cross-check 4866/47 as-run →
    4867/47 effective** — exactly M130. The single
    realtext failure is the KNOWN flake
    `microbenchmark_split_sane` (`text::real::resolve_
    microbench`, a timing-sensitive attribution check in
    veyra-layout, unrelated to this change — no
    veyra-layout code was touched): isolated re-runs
    pass 4/4 plus one logged run
    (`flake-microbenchmark-isolated.log`), the same
    standing proof as M124/M127/M129. TND failure NAMES
    byte-identical to M130 (47/47, `tnd-names.txt` vs
    M130's).
  - **Regressions: 154/154** (`regressions-out.log`) —
    152 + the two new raw gates, clean as-run.
  - **Raw: 16/16** (`raw-out.log`) — 14 + the two new
    scripts.
  - **Gate 3: 23/23** (`gate3-out.log`).
  - **Probes: 11/11 both drivers** (`probe-bidi.log`,
    `probe-cdp.log`); **old probe 3/3 as-run**
    (`probe-old.log`).
  - **JS-compat: 72/0/6 both paths** (`jscompat-bidi.log`,
    `jscompat-cdp.log`) — unchanged by M131, as predicted.

## §7. Parent verification

**Verdict: M131 DONE and verified. The parent re-read the
code, re-ran the builds and both gates from its own shell,
read the builder's negative-control and derivation logs in
full, and re-ran every suite. Every number below is the
parent's own, unless marked "builder".**

### §7.1 Code read (parent)

- CDP `protocol.rs:382-398`: `js_error_to_exception_details`
  now reads `err.line` / `err.column` with
  `saturating_sub(1)` each and `None` → 0. The parent
  diffed the builder's `protocol-fixed.rs` backup against
  the tree: byte-identical.
- BiDi `dispatch.rs:1254-1268`: the same change, the same
  conversion. `dispatch-fixed.rs` backup diffed against
  the tree: byte-identical.
- `parse_boa_position` is gone from code in both files.
  The parent's grep finds it only in three doc-comment
  history notes (`protocol.rs:367`, `dispatch.rs:1256`,
  `runtime.rs:1491`) — intentional record, not live code.
- `runtime.rs:1490`: comment-only edit, no behavior
  change (the parent confirmed the diff touches only the
  comment).
- The replacement unit test (`protocol.rs:454`,
  `exception_details_uses_the_js_error_fields`) and the
  rewritten `exception_details_carries_the_real_message`
  (:487) both set the fields directly (`pub` fields) and
  assert the 1-based → 0-based conversion plus the
  (0,0) fallback. The parent ran them: **5/5 protocol
  tests, exit 0**.

### §7.2 Gates (parent's own runs)

- Raw CDP `raw-exception-line-col-cdp.mjs`: **6/6, exit
  0** (`gate-cdp.log`). Raw BiDi
  `raw-exception-line-col-bidi.mjs`: **6/6, exit 0**
  (`gate-bidi.log`). Both from the parent's own shell,
  debug binary.
- Negative control (builder's logs, read in full by the
  parent): **CDP 1/6, BiDi 2/6** — checks 1, 2, 3, 6
  FAIL with exactly (0,0) in the result AND (CDP) the
  event, descriptions carrying the real positions
  (`(<devtools>:1:7)`, `(3:7)`, `(1:6)`, `(1:5)`);
  check 5 passes on both trees (pinned (0,0)); BiDi
  check 4 passes on both trees by design (§7.7.2). The
  gate sees the defect exactly as specified. Fixed
  files restored byte-identical and re-run 6/6 both
  (builder's restore logs).

### §7.3 Builds

Debug + release exit 0, 3 warnings each — all
"variable does not need to be mutable", the pre-existing
set (parent's own builds; release took 2m 11s).

### §7.4 Battery (parent, attempt 1 — no VM restart)

Complete, exit 0, CLEAN as-run (no flakes at all —
cleaner than the builder's attempt 2, which had the
known `microbenchmark_split_sane` flake in realtext):
**default 1574/0, realtext 1594/0, nodefault 1574/0,
stub 52/0, TND 73/47, fuzz 2000/2000** (slowest 10,564
µs #0), **M11 ✓✓**, **cross-check 4867/47** — exactly
M130. TND failure NAMES byte-identical to M130 AND to
the builder's run (47/47, parent's own
`tnd-names.txt` diffed against both).

### §7.5 Regressions / raw / Gate 3 (parent)

- Regressions: **154/154, clean as-run** — 152 + the
  two new raw gates, zero failures.
- Raw: **16/16**, exit 0. Gate 3: **23/23**, exit 0.
- The wiring change the builder made to the regression
  driver is real and minimal: the parent diffed
  `run-regressions.sh` against M130's — only the `L=`
  line plus 6 lines adding the two gates as named runs
  (M98 precedent). The parent's own 154/154 run used
  that driver, so the count is honest: the pre-existing
  4 named raw runs (M98/M103/M107/M108) plus the 2 new
  ones, on top of the globs.

### §7.6 Probes + jscompat (parent)

- Modern probes **11/11 both drivers**. Old probe **3/3
  as-run** (wiki goto 6,830 ms, innerText 109,530,
  textContent 146,803).
- JS-compat **72/0/6 both paths, exit 0** — unchanged
  by M131, as predicted. Remaining 6: classList,
  firstElementChild, import.meta.resolve, import maps,
  cross-origin modules, navigator.userAgent/platform.

### §7.7 Deviations adjudicated

1. **SyntaxError shape (§4.4.1) — accepted, and the
   parent verified the live evidence.** The plan
   expected the `at line 1, col 7 (native)` shape;
   live, `eval('{{{')` surfaces via the FIRST-FRAME
   shape `(1:5)` → (0,4), and a direct parse error
   (`{{{` as the expression) yields `SyntaxError:
   abrupt end (native)` with NO position at all →
   (0,0). The parent read the C6b line in
   `derive-probe-bidi.log` itself. The gate uses
   `eval('{{{')` → (0,4); the eval doc records the
   correction. The `at line 1, col 7 (native)` shape
   from the M128 comment is a `veyra js-eval` shape,
   not a protocol-evaluate shape — not re-verified
   here, and not this milestone's business.
2. **BiDi check 4 negative control (§4.4.2) — accepted;
   the plan's expectation was wrong, not the gate.**
   BiDi's event path (`log.entryAdded`,
   `type: "javascript"`) carries no line/column fields
   at all, so check 4 (one such event whose text
   contains the message AND its position substring)
   cannot discriminate between trees. The BiDi defect
   proof is checks 1–3 and 6 (the `exceptionDetails`
   fields) — which fail (0,0) on the unmodified tree
   exactly as required. Nothing was bent to make check
   4 pass; it pins the event's existence and text shape.
3. **Regression wiring (§4.4.3) — accepted.** The plan
   said "named runs in run-raw.sh"; the 152 arithmetic
   proves the regression count comes from the globs +
   the 4 named raw runs already in run-regressions.sh,
   and scripts in run-raw.sh alone (M117/M120/M121)
   are NOT counted. Adding the two gates to
   run-regressions.sh (M98 precedent) is the honest
   way to reach the plan's stated 152 → 154 — and the
   parent's own 154/154 run confirms it. The CDP gate
   is the first raw CDP script in the regression count.
4. **No engine behavior change — held.** The only
   `veyra-js` edit is a comment.
5. **No new BiDi unit test — held** (plan preference).
   The raw BiDi gate is the BiDi proof.
6. **Plan risk 1 closed:** no `JsError` without
   populated fields but with a parseable message was
   found — no message parsing was re-added anywhere.

### §7.8 Follow-ups (carried)

- The connect-time event's hardcoded `origin: ""`
  (M130 §2.5) — untouched by M131.
- The module-primitive (0,0) pin (gate check 5, both
  trees): a future fix needs the `.stack` to exist for
  primitive reasons — the M128 limitation, still open.
- The direct-parse-error (0,0) case (`{{{` as the
  expression → `SyntaxError: abrupt end (native)`, no
  position): same family as the module-primitive pin —
  Boa reports no position, so (0,0) is honest today.
- The worker-realms listing flake (M129 §7.5) did NOT
  recur in the M131 parent regression run either.
- M128 follow-ups carried: real `ErrorEvent`
  constructor; timer/inline-handler `window.onerror`;
  `location.hash` setter, `location.assign`/`replace`/
  `reload`. `outerHTML` setter + `XMLSerializer` in
  worker scope (M129).

## §8. Logs

- `~/workspace/m131-logs/` (builder):
  - `protocol-orig.rs`, `dispatch-orig.rs`,
    `runtime-orig.rs` — pre-fix originals (negative
    control source).
  - `protocol-fixed.rs`, `dispatch-fixed.rs`,
    `runtime-fixed.rs` — post-fix files (restore
    verification source).
  - `derive-probe-cdp.log` — live Boa messages for the
    CDP gate's expected numbers (fixed tree).
  - `derive-probe-bidi.log` — live Boa messages for the
    BiDi gate's expected numbers (fixed tree) + the C6b
    direct-parse-error probe (`SyntaxError: abrupt end
    (native)`, no position).
  - `derive-probe-cdp.mjs`, `derive-probe-bidi.mjs` —
    the derivation probe scripts (copies deleted from
    the client dirs after use).
  - `gate-cdp.log` — CDP gate 6/6 (fixed tree).
  - `gate-bidi.log` — BiDi gate 6/6 (fixed tree).
  - `gate-cdp-negctl.log` — CDP gate 1/6 (unmodified
    tree).
  - `gate-bidi-negctl.log` — BiDi gate 2/6 (unmodified
    tree).
  - `gate-cdp-restore.log`, `gate-bidi-restore.log` —
    both gates 6/6 after byte-identical restore.
  - `run-battery.sh`, `run-gate3.sh`, `run-raw.sh`,
    `run-regressions.sh` — suite drivers copied from
    `m130-logs-v/`, `L=` updated in all four (diff =
    only the `L=` line); run-raw.sh gains the two new
    named runs (raw 14 → 16), run-regressions.sh gains
    the two named runs (regressions 152 → 154).
- Final tallies (builder, own runs): builds debug +
  release exit 0, 3 pre-existing warnings each; protocol
  unit tests 5/5; gates CDP **6/6** + BiDi **6/6**
  (negctl CDP 1/6, BiDi 2/6 — see §4.3; restore re-run
  6/6 both); battery attempt 2 **1574/1593+1
  flake/1574/52** as-run → **1574/1594/1574/52
  effective**, TND 73/47 (names identical to M130),
  fuzz 2000/2000 (slowest 11,079 µs #0), M11 ✓✓,
  cross-check **4867/47 effective**; regressions
  **154/154**; raw **16/16**; Gate 3 **23/23**; probes
  **11/11 both**; old probe **3/3 as-run** (wiki goto
  8,132 ms, innerText 109,530, textContent 146,803);
  jscompat **72/0/6 both, exit 0**.
- **Parent verification tallies (own runs, see §7):**
  builds debug + release exit 0, 3 pre-existing warnings
  each; protocol unit tests 5/5; gates CDP **6/6** +
  BiDi **6/6** (own runs, exit 0); battery attempt 1
  **1574/1594/1574/52** clean as-run (no flakes at all),
  TND 73/47 (failure names byte-identical to M130 AND
  to the builder's run), fuzz 2000/2000 (slowest
  10,564 µs #0), M11 ✓✓, cross-check **4867/47**;
  regressions **154/154** clean as-run; raw **16/16**;
  Gate 3 **23/23**; probes **11/11 both**; old probe **3/3
  as-run** (wiki goto 6,830 ms, innerText 109,530,
  textContent 146,803); jscompat **72/0/6 both, exit 0**.
  Parent logs: `~/workspace/m131-logs-v/`.
