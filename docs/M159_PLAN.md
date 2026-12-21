# M159 — `meter` / `progress` / `output` value IDL — Plan

Chain item 3 of 25. El ordered all gaps fixed after M156 (2026-12-01 00:47 WIB), chain-style, no choice per milestone. M158 is DONE & verified (gate 20/20 + 19/19, battery 1805/1825/1805/66, regressions 189/189, jscompat 80/0/0 both, `veyra-js --lib` 273/273).

## §0. Audit (parent)

M154 shipped the three constructors (`HTMLMeterElement`, `HTMLOutputElement`, `HTMLProgressElement`) with `.labels` only — the install arm in `crates/veyra-js/src/bindings.rs` (~line 2425) is shared with `HTMLButtonElement` and carries the comment "M154: `.labels` only (no other IDL for these three beyond constructor existence)". **No value IDL exists at all**: no `value`/`min`/`max`/`low`/`high`/`optimum` on meter, no `value`/`max`/`position` on progress, no `value`/`defaultValue`/`type` on output — a grep for `Meter|Progress|Output` in `bindings.rs` finds only the constructor table (lines 2335–2342), the shared arm, and the three `.labels` installs. There is also **no double-attribute reflection helper** anywhere in `bindings.rs` (the only `f64` conversions are ad-hoc: `point_args` ~line 5208, canvas width/height casts ~lines 2528/2547). The builder creates one.

**Spec ground — the builder fetches the live HTML Standard text first** (the M157/M158 pattern: fetch, quote the section, follow it verbatim; do not code from this plan's memory of the spec). The sections are "the meter element", "the progress element", "the output element" (HTML Standard §4.10). The plan's expectations below are what the live text must confirm; if the live text contradicts any of them, the live text wins and the builder records the correction in the eval §4.

## §1. Scope

### M159 ships

- **Meter** (`HTMLMeterElement`): `value`, `min`, `max`, `low`, `high`, `optimum` — all `double`, get + set, reflecting the same-named content attributes. Expected defaults (verify from live text): `value` 0, `min` 0, `max` 1, `low` = min, `high` = max, `optimum` = (min + max) / 2. Expected clamping (verify): the returned `value` is clamped into [min, max]; `min`/`max`/`low`/`high`/`optimum` follow the spec's "limited to only non-negative numbers" / default rules as written.
- **Progress** (`HTMLProgressElement`): `value`, `max` — `double`, get + set, reflecting the same-named content attributes (expected defaults: `value` 0, `max` 1); `position` — readonly `double`: -1 when indeterminate (no `value` attribute), else `value / max` (verify the max ≤ 0 edge from live text).
- **Output** (`HTMLOutputElement`): `value` — `DOMString`, get + set (the element's value; dirty-flag semantics per the live text); `defaultValue` — `DOMString`, get + set (reflects the descendant text content); `type` — readonly `DOMString`, always `"output"`.

### Out of scope (unchanged)

- `form` / `name` on `output` (form association — chain item 6, with `document.forms` + `input.name`/`placeholder`).
- `valueAsNumber` / `valueAsDate` (inputs only), constraint validation (`checkValidity` etc. — M66 Tier 2 family).
- Rendering of meter/progress (no paint change; the values are IDL-only).
- `labels` (already shipped in M154 — do not touch).

## §2. Design

One file: `crates/veyra-js/src/bindings.rs` (+ unit tests in the same file's test module).

- Split the shared install arm: `HTMLMeterElement` → new `install_meter_members`, `HTMLProgressElement` → new `install_progress_members`, `HTMLOutputElement` → new `install_output_members` (each keeps the existing `install_labels_accessor` call). `HTMLButtonElement` keeps the old arm unchanged.
- New small helper for double reflection (one place, used by all six meter doubles + the two progress doubles): parse the content attribute with the HTML "rules for parsing floating-point number values" (missing or invalid → the spec default for that member); the getter applies the spec's clamping/defaulting; the setter writes the content attribute (canonical form per the spec — the builder confirms from live text whether the setter stores the raw JS number string or a normalized form).
- Output `value`/`defaultValue` follow the live text's dirty-flag rules: `defaultValue` get returns the descendant text content, set replaces it; `value` get returns the dirty value when set, else the default value; `value` set sets the dirty flag. `type` is a constant `"output"` getter.
- Unit tests: one per member family at minimum (meter defaults + reflection + clamping, progress indeterminate vs determinate + position, output value/defaultValue/type + dirty flag). New total = 273 + N (builder states N in the report-back).

## §3. Gates

Two new gate scripts (CDP `playwright-meter-progress-output.mjs` + BiDi twin `puppeteer-meter-progress-output-bidi.mjs`, derived verbatim from the CDP script by the M158 derivation pattern — fixture + COLLECT shared, only harness/check-list differ). Regressions 189 → **191**.

Checks (each a total evaluate, the M157 lesson — try/catch returning an error object, never an unguarded call):

1. Meter defaults (no attributes): `value 0, min 0, max 1, low 0, high 1, optimum 0.5`.
2. Meter reflection: attributes `value/min/max/low/high/optimum` read back exactly.
3. Meter setters write through to the attributes (`getAttribute` agrees).
4. Meter clamping: `value` above `max` reads back `max`; below `min` reads back `min` (verify the exact clamp rule from live text — if the spec clamps elsewhere, pin what it says).
5. Meter invalid/missing attribute → the spec default for that member.
6. Progress indeterminate (no `value` attr): `value 0`, `position -1`.
7. Progress determinate: `value`/`max` reflect; `position === value / max`.
8. Progress setter: setting `value` makes an indeterminate bar determinate.
9. Output `type === "output"`, readonly (assignment is a no-op in sloppy mode — pin the read-back, not a throw).
10. Output `defaultValue` reflects text content; setting it replaces the text.
11. Output `value` follows the dirty flag (set `value` → reads back the set value while `defaultValue` is unchanged; fresh element reads its text content).
12. `instanceof` / prototype shape: `meter instanceof HTMLMeterElement`, `progress instanceof HTMLProgressElement`, `output instanceof HTMLOutputElement`; `meter.labels` still works (M154 regression guard).

The builder numbers the checks c1–c12 in the scripts and states the oracle for each in the eval §3.2.

## §4. Verification (builder)

Log dir `~/workspace/m159-logs/`; copy all 4 drivers from `m158-followup-logs-v` (battery, regressions, raw, gate3), update the hardcoded `L=` in EVERY one, diff before the first run. `cargo build --offline` (debug + release) BEFORE gates; preserve new binary shas.

- Gates **12/12 CDP + 12/12 BiDi** (or the builder's numbered total if the check list changes — state it).
- Negctl vs the M158 binary (debug `a3d799a7…`, sha-verify before swap, restore + cmp after): expect **0/12 + 0/12** — no value IDL exists there at all, so every check must fail (the discriminator is the whole surface).
- Battery expect 1805+N / 1825+N / 1805+N / 66 (N = new unit tests), TND 103/47, fuzz 2000/2000, M11 ✓✓ (any deviation explained check-by-check).
- Regressions **191/191**; raw 16/16; Gate 3 23/23; probes modern 11/11 both + old 3/3; jscompat 80/0/0 both + 6/6; `veyra-js --lib` new total.
- Suites sequential; `pgrep -x veyra` + kill stragglers by PID before swaps; restore the preserved `cargo build` binary after any `cargo test`.

## §5. Report-back

One concise message: the live-text citations (section + the exact default/clamp rules that governed the code), the diff summary (new functions + helper), gate tallies with the new binary shas, negctl, battery, regressions/raw/Gate 3/probes/jscompat, `veyra-js --lib` total, and every deviation from this plan with its cause. All long output goes to log files in `~/workspace/m159-logs/`, never in the report-back.
