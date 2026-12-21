# M131 — PLAN: `exceptionDetails` line/column (0,0) → `JsError.line`/`column`

**Milestone:** M131 — M96 follow-up: `exceptionDetails` lineNumber/columnNumber report (0,0) on both drivers
**Status:** PLAN (El 2026-11-23 15:56 WIB: "Gas" on the parent's M96 recommendation — first pick after the M123–M130 chain closed)
**Eval doc:** `docs/EXCEPTION_LINE_COLUMN_EVALUATION.md` (§§0–6 builder, §7 parent, §8 logs)
**Wrap-up numbers:** ED **§138**, ARCH **§3.134**
**Builder logs:** `~/workspace/m131-logs/`, parent `~/workspace/m131-logs-v/`, drivers copied from `m130-logs-v/`
**Baselines (parent-verified M130, final):** battery 1574/1594/1574/52, TND 73/47, fuzz 2000/2000, cross-check 4867/47; regressions 152; raw 14/14, Gate 3 23/23, probes 11/11 both, old probe 3/3 as-run; jscompat 72/0/6 both paths.

## §0. Summary

M128 proved live (raw-CDP probe `~/workspace/m128-logs/m96-line-probe.log`) that every throw reports `exceptionDetails` lineNumber/columnNumber = (0,0) while the `description` carries the position — in BOTH drivers. Root cause, proven by the parent's audit (2026-11-23): both protocol layers ignore the populated `JsError.line`/`column` fields (M128, `runtime.rs:138-145`, 1-based, frame-first via `parse_boa_error_position`) and instead call their own DUPLICATED `parse_boa_position(&err.message)` helper, which searches for `" at:"` — a substring that occurs in NO observed Boa 0.22.0 message shape (`Error: boom-1 (<devtools>:1:39)` + `at <main> (<devtools>:1:16)`). The fix: use the fields. Delete both helpers. Update the tests and the stale comments. No engine change, no new protocol surface, no new behavior except the two numbers becoming real.

## §1. Evidence (parent-audited, 2026-11-23)

- **CDP** `crates/veyra-devtools/src/protocol.rs:385`: `let (line, col) = parse_boa_position(&err.message).unwrap_or((0, 0));` inside `js_error_to_exception_details` (:382). The helper (:349) searches for `" at:"`, splits on `:`, subtracts 1. Its own unit test (:466 `boa_position_parses_and_is_zero_based`) asserts on the synthetic string `"Error: boom (unknown at:1:7)"` — a shape Boa 0.22.0 never emits.
- **BiDi** `crates/veyra-bidi/src/dispatch.rs:1255`: the identical line, identical duplicated helper (:1277). No unit tests for it in dispatch.rs.
- **The fields exist and are populated.** `JsError { message, filename, line: Option<u32>, column: Option<u32> }` (`crates/veyra-js/src/runtime.rs:138-145`); the struct doc says both are 1-based and "CDP converts to 0-based at the protocol layer (M96)". `boa_error_to_js` (:1540) populates them from `parse_boa_error_position` (:1494, frame-first, three shapes: first stack frame, first-line trailing position, `at line 1, col 7 (native)`); 8 call sites (:2014, :2039, :2077, :2233, :2274, :2452, :2616, :2645, :2683). The module-arm rejection path (:3317) populates from the reason's `.stack` when present; primitive reasons → (None, None) → honest (0,0) — the known M128 limitation, UNCHANGED by this milestone.
- **All four `js_error_to_exception_details` call sites get the fix for free** — they all take `&JsError` already:
  - CDP `server.rs:1467` — the `Runtime.exceptionThrown` event (`exception_event_texts`; the M96 probe path). Its own comment says the helper is shared with the evaluate mapping "reusing it keeps the two in agreement" — so one fix covers the event AND the evaluate result.
  - CDP `server.rs:3708` — `Runtime.evaluate`; `:3955` — `Runtime.callFunctionOn`.
  - BiDi `dispatch.rs:1391` — `script.evaluate` / `callFunction`.
- **Live evidence (M96 probe, parent-read):** throw-new-Error → `{"lineNumber":0,"columnNumber":0, "description":"Error: boom-1 (<devtools>:1:39)\n at <main> (<devtools>:1:16)\n at <main> (<devtools>:1:39)"}`; multiline throw → (0,0) with `(3:30)` in the description; native TypeError → (0,0) with `(1:20)`. All three shapes carry positions the current helper cannot see.
- **Stale comments to update:** BiDi `dispatch.rs:1247-1253` says "line/column are real, parsed from Boa's message (0, 0 when unparseable — never fabricated)" — wrong after the fix (they come from the fields). `runtime.rs:1490` says M96's `parse_boa_position` "is left untouched here" — no longer true.

## §2. Design

### §2.1 Use the fields, delete both helpers

In BOTH `js_error_to_exception_details` functions, replace
`parse_boa_position(&err.message).unwrap_or((0, 0))` with the fields:

```rust
let line = err.line.map_or(0, |l| l.saturating_sub(1));
let col = err.column.map_or(0, |c| c.saturating_sub(1));
```

- The fields are 1-based (struct doc); both protocols want 0-based → `saturating_sub(1)`, exactly what the old helper did.
- `None` → 0, honestly: host-constructed `JsError::new(...)` errors and module-throw primitive reasons have no position, and (0,0) is the honest report — NEVER fabricate.
- Delete `parse_boa_position` in BOTH files (protocol.rs:349, dispatch.rs:1277). They are duplicated dead code after the change; do NOT keep one "just in case" — the message-parse path is proven broken (it matches no observed shape) and the fields are the source of truth. Verify with grep that no other caller exists (the parent's audit found only the two call sites + the protocol.rs test).

### §2.2 Tests — replace, don't just delete (count discipline)

- protocol.rs `boa_position_parses_and_is_zero_based` (:466): REPLACE with a test for the new mapping — a `JsError` with `line = Some(3), column = Some(5)` maps to lineNumber 2 / columnNumber 4, and a `JsError::new(...)` with no fields maps to (0,0). (`line`/`column` are `pub` fields; set them directly.)
- protocol.rs `exception_details_carries_the_real_message` (:491): REWRITE to set the fields on the error (`err.line = Some(3); err.column = Some(5);`) and keep asserting lineNumber 2 / columnNumber 4 — the old version asserted the message-parse behavior and would FAIL (0,0) after the fix.
- Net test count UNCHANGED (one replaced, one rewritten) → battery tallies must match M130 exactly (1574/1594/1574/52, cross-check 4867/47). If the tally moves by anything other than 0, stop and investigate.
- No dispatch.rs unit tests exist for the helper — nothing to delete there. If the builder adds a BiDi-side unit test, it must be a REPLACEMENT-neutral addition: add one, remove nothing else, and record the +1 × 3 phases delta explicitly. Prefer no new test on the BiDi side — the raw gate (§4) is the BiDi proof.

### §2.3 Non-goals

- No engine change (`veyra-js` untouched — the fields and the parser already exist).
- No `stackTrace` (Veyra has none; the M96 plan forbids faking one).
- No change to the module-primitive (0,0) case — pin it in the gate (§4), don't "fix" it here.
- No change to `exception_url`, `exceptionId`, `text`, or `description`.
- No BiDi `message` handling change (the `let _ = &err.message;` note in dispatch.rs stays).

## §3. Implementation

1. CDP `protocol.rs`: use the fields in `js_error_to_exception_details` (:385); delete `parse_boa_position` (:349); replace the `boa_position_parses_and_is_zero_based` test; rewrite `exception_details_carries_the_real_message`; update the helper's doc comment block if it references the parse path.
2. BiDi `dispatch.rs`: same change in `js_error_to_exception_details` (:1255); delete `parse_boa_position` (:1277); update the fn doc comment (:1247-1253) to say the line/column come from `JsError.line`/`column` (1-based, 0-based at the wire), (0,0) when absent.
3. `runtime.rs:1490` comment: update the "left untouched here" note to point at M131.
4. Grep-verify: zero references to `parse_boa_position` remain anywhere in the workspace (code, tests, docs except the eval doc's history section).
5. Gates (§4). Battery / regressions / raw / Gate 3 / probes / jscompat (§5).

## §4. Gates

Two RAW protocol scripts (protocol-level assertions — the M96 probe tradition, no driver evaluate semantics in the way), added as named runs to `run-raw.sh` (M107/M108/M117/M120 precedent) → regressions **152 → 154**.

### Gate 1 — raw CDP `crates/veyra-devtools/tests/client/raw-exception-line-col-cdp.mjs`

Spawn `veyra devtools` (loopback fixture page that throws), raw WebSocket CDP. For each throw shape, assert BOTH the evaluate-result `exceptionDetails` AND the `Runtime.exceptionThrown` event (both go through the same helper — the gate pins both):
1. `throw new Error('boom-1')` via `Runtime.evaluate` — expect lineNumber/columnNumber = the throw-site position from the description's frame (derive from the actual Boa message at build time; the M96 probe's description showed `(1:39)` for this shape — the builder MUST print the message and compute, not hardcode blindly; record the derived numbers in the eval doc).
2. Multiline throw (throw on line 3) — expect the line-3 position (M96 probe: `(3:30)`).
3. Native `TypeError` (`null.x`) — expect its position (M96 probe: `(1:20)`).
4. Page-script throw (loopback fixture, `Runtime.enable` + wait for `exceptionThrown`) — expect the script's real line/column, not (0,0).
5. Module-throw of a primitive reason — expect **(0,0)** pinned honestly (no `.stack` → no position; this is the known limitation, not a failure).
6. `SyntaxError` (`eval('{{{')` or equivalent) — expect the `at line 1, col 7 (native)` shape to surface as a real position (shape (3) of `parse_boa_error_position`).
Every evaluate races a 10 s watchdog (a hang is a recorded failure, not a stuck script).

**Negative control (REQUIRED):** the same script on the unmodified tree must show (0,0) for checks 1–4 and 6 (the M96 probe log is pre-recorded evidence, but the builder must run it live — the control proves the gate can see the defect). Check 5 shows (0,0) on BOTH trees (pinned limitation).

### Gate 2 — raw BiDi `crates/veyra-bidi/tests/client/raw-exception-line-col-bidi.mjs`

Same six checks via raw BiDi WebSocket (`script.evaluate` → `exceptionDetails.lineNumber`/`columnNumber`; `script.addPreloadScript` or a navigating page script for the event equivalent — BiDi surfaces page-script throws via `log.entryAdded` / `script` events; the builder picks the honest BiDi observable and records which one in the eval doc). Same negative control on the unmodified tree (0,0 for checks 1–4, 6).

### Gate 3 — existing driver suites must stay green

No driver-gate change is needed: the M96/M128 driver gates assert `pageerror` text, not positions. The raw gates are the proof. The builder runs the full regression suite (§5) to prove nothing else moved.

## §5. Expected tallies

- No engine test added; unit-test count net 0 (§2.2) → battery **1574/1594/1574/52**, TND **73/47**, fuzz **2000/2000**, M11 ✓✓, cross-check **4867/47** — exactly M130.
- Regressions **152 → 154** (the two new raw scripts); raw **14 → 16** named runs (the two scripts are IN run-raw.sh, so the raw count moves too — record both); Gate 3 **23/23**; probes **11/11 both**; old probe **3/3**; jscompat **72/0/6 both**.
- If any tally differs, stop and investigate — especially a battery move (it would mean the test replacement wasn't count-neutral) or a regression move other than +2.

## §6. Risks

1. **A `JsError` that reaches the helpers WITHOUT populated fields but WITH a parseable message.** The parent's audit found no such path: every Boa-origin error goes through `boa_error_to_js` (populated) or the module-rejection path (populated-or-None). If the builder finds one, it must say so in the eval doc with a code reference — do NOT silently re-add message parsing.
2. **1-based vs 0-based.** The struct doc says 1-based; both protocols want 0-based. `saturating_sub(1)` on each field, tested by the replacement unit test. A wrong conversion shows up immediately in the raw gates (off by one vs the description's frame).
3. **The gate's expected numbers.** Boa message positions depend on the exact expression text (e.g. `(<devtools>:1:39)` for one shape). The builder derives them from the observed messages at build time and records them — never hardcode from the M96 log without re-deriving (the fixture/expression text differs).
4. **The (0,0) pin (check 5).** A reviewer could read it as a failure. The eval doc must state it is the known M128 limitation (primitive module reason, no `.stack`), pinned so a future fix can flip it.
